//! Purpose:
//! Table-driven probes for the runtime-name property ladders: one data row per `(class, name)` and
//! ONE scan loop per helper, instead of a class compare, a name compare and a body per pair.
//!
//! Called from:
//! - The Mixed-receiver write, read and removal ladders (`runtime_property_writes`,
//!   `dynamic_property_read_entry`), which keep their inline arms for everything a row cannot
//!   describe (readonly, hooked, packed, reference and class-specific actions).
//!
//! Key details:
//! - A row is eight words: name pointer, name length, class id, flags (subtree bit and kind), name
//!   hash, slot offset, refusal descriptor and a second record (the uninitialized-read throw
//!   record). The table ends with a row whose name pointer is zero. Rows are data, so a class that declares a plain slot
//!   costs table words and no instruction.
//! - The scan runs where the first inline probe of the ladder would: the ladder's frame holds the
//!   runtime name at `[sp]` and `[sp + 8]` and the receiver object at `[sp + 16]`. The cursor lives
//!   in the function's `dyn_row_cell` (a frame cell), which is also how a shared body reaches the
//!   matched row at any stack depth: the row supplies the offset and the descriptors that used to
//!   be baked into one body per `(class, name)`.
//! - Two lookups. A table of EXACT-class rows is sorted by class id and searched by the class (the
//!   read and removal ladders). A table with subtree rows is sorted by the hash of the name and
//!   searched by it (the write ladder), so a run time write costs one hash of the name and a
//!   binary search, whatever the number of rows; only the rows of one name are walked in order.
//! - Order is first match wins, exactly the ladder's order. A name is moved into the table only
//!   when EVERY arm of that name is a row, so an inline arm never has to run before or after a row
//!   of the same name.
//! - The name length is compared before the byte comparison, so only same-length names pay the
//!   `__rt_str_eq` call.

use super::*;
use crate::codegen_support::data_section::DataWord;
use crate::codegen_support::emit::Emitter;

/// Bytes of one row.
pub(super) const ROW_BYTES: usize = 64;
/// Row word holding the flags: bit 0 is the subtree flag, bit 1 marks a class-only row, the kind
/// sits above bit 8.
const FLAGS_FIELD: usize = 24;
/// Row word holding the slot offset.
pub(super) const OFFSET_FIELD: usize = 40;
/// Row word holding the refusal descriptor pointer.
pub(super) const DESCRIPTOR_FIELD: usize = 48;
/// Row word holding the second record pointer.
pub(super) const RECORD_FIELD: usize = 56;

/// One `(class, name)` row of a runtime-name table.
pub(super) struct DynPropRow {
    /// The property name the row answers for.
    pub name: String,
    /// The class id the row tests, exactly or as the root of a subtree.
    pub class_id: u64,
    /// Whether the test covers the class's subclasses too.
    pub subtree: bool,
    /// The body the row selects; the ladder's dispatch maps it to a label.
    pub kind: u64,
    /// The slot's byte offset inside the object.
    pub offset: u64,
    /// Data symbol of the refusal descriptor, when the body needs one.
    pub descriptor: Option<String>,
    /// Data symbol of the second record, when the body needs one.
    pub record: Option<String>,
    /// A class-only row: it answers every name its class does not declare, and sorts after the
    /// class's named rows (the name is empty and never compared).
    pub any_name: bool,
}

/// The hash of a property name the tables are keyed by: `h = h * 31 + byte`, wrapping.
fn name_hash(name: &[u8]) -> u64 {
    name.iter().fold(0u64, |hash, byte| hash.wrapping_mul(31).wrapping_add(u64::from(*byte)))
}

/// How a table's rows are ordered for its lookup.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RowOrder {
    /// The caller sorted the rows by class id (exact-class rows).
    ByClass,
    /// Rows are sorted by the hash of the name; the order of rows of one name stays the caller's.
    ByNameHash,
}

/// Builds the data table of `rows` and returns its symbol.
///
/// The table is interned by content, so two helpers with the same rows share it.
pub(super) fn add_row_table(ctx: &mut FunctionContext<'_>, rows: &[DynPropRow], order: RowOrder) -> String {
    let mut sorted = rows.iter().collect::<Vec<_>>();
    if order == RowOrder::ByNameHash {
        sorted.sort_by_key(|row| name_hash(row.name.as_bytes()));
    }
    let mut words = Vec::with_capacity(rows.len() * 8 + 8);
    for row in sorted {
        let (label, len) = ctx.data.add_string(row.name.as_bytes());
        words.push(DataWord::Symbol(label));
        words.push(DataWord::U64(len as u64));
        words.push(DataWord::U64(row.class_id));
        words.push(DataWord::U64(u64::from(row.subtree) | (u64::from(row.any_name) << 1) | (row.kind << 8)));
        words.push(DataWord::U64(name_hash(row.name.as_bytes())));
        words.push(DataWord::U64(row.offset));
        words.push(row.descriptor.clone().map_or(DataWord::U64(0), DataWord::Symbol));
        words.push(row.record.clone().map_or(DataWord::U64(0), DataWord::Symbol));
    }
    for _ in 0..8 {
        words.push(DataWord::U64(0));
    }
    ctx.data.add_words(words)
}

/// Loads the matched row's address into `reg` from the function's row cell.
pub(super) fn emit_load_row(ctx: &mut FunctionContext<'_>, reg: &str) -> Result<()> {
    let cell = ctx.dyn_row_cell()?;
    abi::load_at_offset(ctx.emitter, reg, cell);
    Ok(())
}

/// Stores `reg` (a row address) into the function's row cell.
fn emit_store_row(ctx: &mut FunctionContext<'_>, reg: &str) -> Result<()> {
    let cell = ctx.dyn_row_cell()?;
    abi::store_at_offset(ctx.emitter, reg, cell);
    Ok(())
}

/// Emits the lookup in a table sorted by name hash (see [`RowOrder::ByNameHash`]).
///
/// The runtime name is hashed, the first row with that hash is found by a binary search over the
/// `row_count` rows, and the rows of that hash are walked in table order: a row matches when the
/// name bytes are equal and the receiver is the row's class (exactly, or as an instance of its
/// root for a subtree row). Control continues at `found_label` with the matched row in the row
/// cell, or at `miss_label`.
pub(super) fn emit_row_scan_by_name_hash(
    ctx: &mut FunctionContext<'_>,
    table: &str,
    row_count: usize,
    found_label: &str,
    miss_label: &str,
) -> Result<()> {
    let hash_loop = ctx.next_label("dyn_row_hash");
    let hashed = ctx.next_label("dyn_row_hashed");
    let search = ctx.next_label("dyn_row_search");
    let upper = ctx.next_label("dyn_row_upper");
    let searched = ctx.next_label("dyn_row_searched");
    let loop_label = ctx.next_label("dyn_row_loop");
    let next_label = ctx.next_label("dyn_row_next");
    let subtree_label = ctx.next_label("dyn_row_subtree");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("ldr x1, [sp]");                            // the runtime name's bytes
            ctx.emitter.instruction("ldr x2, [sp, #8]");                        // the runtime name's length
            ctx.emitter.instruction("mov x14, #0");                             // the running hash
            ctx.emitter.instruction("mov x6, #31");                             // the hash multiplier
            ctx.emitter.instruction(&format!("cbz x2, {}", hashed));            // an empty name hashes to zero
            ctx.emitter.label(&hash_loop);
            ctx.emitter.instruction("ldrb w5, [x1], #1");                       // the next name byte
            ctx.emitter.instruction("madd x14, x14, x6, x5");                   // hash = hash * 31 + byte
            ctx.emitter.instruction("subs x2, x2, #1");                         // one byte fewer
            ctx.emitter.instruction(&format!("b.ne {}", hash_loop));            // hash every byte
            ctx.emitter.label(&hashed);
            abi::emit_symbol_address(ctx.emitter, "x13", table);
            ctx.emitter.instruction("mov x10, #0");                             // lower bound of the search
            abi::emit_load_int_immediate(ctx.emitter, "x11", row_count as i64); // upper bound of the search
            ctx.emitter.label(&search);
            ctx.emitter.instruction("cmp x10, x11");                            // is the range empty
            ctx.emitter.instruction(&format!("b.hs {}", searched));             // the first row of the hash (or the end) is found
            ctx.emitter.instruction("add x12, x10, x11");                       // sum of the bounds
            ctx.emitter.instruction("lsr x12, x12, #1");                        // the middle row
            ctx.emitter.instruction("add x15, x13, x12, lsl #6");               // its address
            ctx.emitter.instruction("ldr x15, [x15, #32]");                     // its name hash
            ctx.emitter.instruction("cmp x15, x14");                            // below the runtime hash?
            ctx.emitter.instruction(&format!("b.hs {}", upper));                // not below: the hash starts at or before the middle
            ctx.emitter.instruction("add x10, x12, #1");                        // below: search the rows after the middle
            ctx.emitter.instruction(&format!("b {}", search));                  // continue the search
            ctx.emitter.label(&upper);
            ctx.emitter.instruction("mov x11, x12");                            // search the rows up to the middle
            ctx.emitter.instruction(&format!("b {}", search));                  // continue the search
            ctx.emitter.label(&searched);
            ctx.emitter.instruction("add x9, x13, x10, lsl #6");                // the first row with this hash or above
            ctx.emitter.label(&loop_label);
            ctx.emitter.instruction("ldr x3, [x9]");                            // the row's name pointer
            ctx.emitter.instruction(&format!("cbz x3, {}", miss_label));        // the zero row ends the table
            ctx.emitter.instruction("ldr x15, [x9, #32]");                      // the row's name hash
            ctx.emitter.instruction("cmp x15, x14");                            // still the runtime name's hash?
            ctx.emitter.instruction(&format!("b.ne {}", miss_label));           // the rows of this hash are exhausted
            ctx.emitter.instruction("ldr x4, [x9, #8]");                        // the row's name length
            ctx.emitter.instruction("ldr x2, [sp, #8]");                        // the runtime name's length
            ctx.emitter.instruction("cmp x4, x2");                              // only a name of the same length can match
            ctx.emitter.instruction(&format!("b.ne {}", next_label));           // another length: next row
            emit_store_row(ctx, "x9")?;
            ctx.emitter.instruction("ldr x1, [sp]");                            // the runtime name's bytes
            ctx.emitter.instruction("bl __rt_str_eq");                          // compare the bytes
            emit_load_row(ctx, "x9")?;
            ctx.emitter.instruction(&format!("cbz x0, {}", next_label));        // another name: next row
            ctx.emitter.instruction("ldr x10, [x9, #24]");                      // the flags
            ctx.emitter.instruction("ldr x11, [x9, #16]");                      // the row's class id
            ctx.emitter.instruction("tst x10, #1");                             // the subtree bit
            ctx.emitter.instruction(&format!("b.ne {}", subtree_label));        // a subtree row asks the class matcher
            ctx.emitter.instruction("ldr x12, [sp, #16]");                      // the receiver object
            ctx.emitter.instruction("ldr x12, [x12]");                          // its class id
            ctx.emitter.instruction("cmp x12, x11");                            // the exact class
            ctx.emitter.instruction(&format!("b.eq {}", found_label));          // the row answers this receiver
            ctx.emitter.instruction(&format!("b {}", next_label));              // another class: next row
            ctx.emitter.label(&subtree_label);
            ctx.emitter.instruction("ldr x0, [sp, #16]");                       // the receiver object
            ctx.emitter.instruction("mov x1, x11");                             // the subtree root's class id
            ctx.emitter.instruction("mov x2, #0");                              // a class, not an interface
            ctx.emitter.instruction("bl __rt_exception_matches");               // does the receiver extend the root
            ctx.emitter.instruction(&format!("cbnz x0, {}", found_label));      // the row answers this receiver
            emit_load_row(ctx, "x9")?;
            ctx.emitter.label(&next_label);
            ctx.emitter.instruction("ldr x14, [x9, #32]");                      // the hash the next row must share
            ctx.emitter.instruction(&format!("add x9, x9, #{}", ROW_BYTES));    // advance to the next row
            ctx.emitter.instruction(&format!("b {}", loop_label));              // keep scanning
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rsi, QWORD PTR [rsp]");                // the runtime name's bytes
            ctx.emitter.instruction("mov rcx, QWORD PTR [rsp + 8]");            // the runtime name's length
            ctx.emitter.instruction("xor r10d, r10d");                          // the running hash
            ctx.emitter.instruction("test rcx, rcx");                           // an empty name hashes to zero
            ctx.emitter.instruction(&format!("je {}", hashed));                 // nothing to hash
            ctx.emitter.label(&hash_loop);
            ctx.emitter.instruction("movzx edx, BYTE PTR [rsi]");               // the next name byte
            ctx.emitter.instruction("imul r10, r10, 31");                       // hash * 31
            ctx.emitter.instruction("add r10, rdx");                            // + byte
            ctx.emitter.instruction("inc rsi");                                 // advance
            ctx.emitter.instruction("dec rcx");                                 // one byte fewer
            ctx.emitter.instruction(&format!("jne {}", hash_loop));             // hash every byte
            ctx.emitter.label(&hashed);
            abi::emit_symbol_address(ctx.emitter, "r8", table);
            ctx.emitter.instruction("xor r9d, r9d");                            // lower bound of the search
            abi::emit_load_int_immediate(ctx.emitter, "rsi", row_count as i64); // upper bound of the search
            ctx.emitter.label(&search);
            ctx.emitter.instruction("cmp r9, rsi");                             // is the range empty
            ctx.emitter.instruction(&format!("jae {}", searched));              // the first row of the hash (or the end) is found
            ctx.emitter.instruction("lea rax, [r9 + rsi]");                     // sum of the bounds
            ctx.emitter.instruction("shr rax, 1");                              // the middle row
            ctx.emitter.instruction("mov rdx, rax");                            // copy the middle index
            ctx.emitter.instruction("shl rdx, 6");                              // its byte offset
            ctx.emitter.instruction("add rdx, r8");                             // its address
            ctx.emitter.instruction("mov rdx, QWORD PTR [rdx + 32]");           // its name hash
            ctx.emitter.instruction("cmp rdx, r10");                            // below the runtime hash?
            ctx.emitter.instruction(&format!("jae {}", upper));                 // not below: the hash starts at or before the middle
            ctx.emitter.instruction("lea r9, [rax + 1]");                       // below: search the rows after the middle
            ctx.emitter.instruction(&format!("jmp {}", search));                // continue the search
            ctx.emitter.label(&upper);
            ctx.emitter.instruction("mov rsi, rax");                            // search the rows up to the middle
            ctx.emitter.instruction(&format!("jmp {}", search));                // continue the search
            ctx.emitter.label(&searched);
            ctx.emitter.instruction("mov r11, r9");                             // the first row with this hash or above
            ctx.emitter.instruction("shl r11, 6");                              // as a byte offset
            ctx.emitter.instruction("add r11, r8");                             // as an address
            ctx.emitter.label(&loop_label);
            ctx.emitter.instruction("mov rdx, QWORD PTR [r11]");                // the row's name pointer
            ctx.emitter.instruction("test rdx, rdx");                           // the zero row ends the table
            ctx.emitter.instruction(&format!("je {}", miss_label));             // no row matched
            ctx.emitter.instruction("mov rax, QWORD PTR [r11 + 32]");           // the row's name hash
            ctx.emitter.instruction("cmp rax, r10");                            // still the runtime name's hash?
            ctx.emitter.instruction(&format!("jne {}", miss_label));            // the rows of this hash are exhausted
            ctx.emitter.instruction("mov rcx, QWORD PTR [r11 + 8]");            // the row's name length
            ctx.emitter.instruction("mov rsi, QWORD PTR [rsp + 8]");            // the runtime name's length
            ctx.emitter.instruction("cmp rcx, rsi");                            // only a name of the same length can match
            ctx.emitter.instruction(&format!("jne {}", next_label));            // another length: next row
            emit_store_row(ctx, "r11")?;
            ctx.emitter.instruction("mov rdi, QWORD PTR [rsp]");                // the runtime name's bytes
            ctx.emitter.instruction("call __rt_str_eq");                        // compare the bytes
            emit_load_row(ctx, "r11")?;
            ctx.emitter.instruction("test rax, rax");                           // did the bytes match
            ctx.emitter.instruction(&format!("je {}", next_label));             // another name: next row
            ctx.emitter.instruction("mov r10, QWORD PTR [r11 + 24]");           // the flags
            ctx.emitter.instruction("mov rdx, QWORD PTR [r11 + 16]");           // the row's class id
            ctx.emitter.instruction("test r10, 1");                             // the subtree bit
            ctx.emitter.instruction(&format!("jne {}", subtree_label));         // subtree row
            ctx.emitter.instruction("mov r10, QWORD PTR [rsp + 16]");           // the receiver object
            ctx.emitter.instruction("mov r10, QWORD PTR [r10]");                // its class id
            ctx.emitter.instruction("cmp r10, rdx");                            // the exact class
            ctx.emitter.instruction(&format!("je {}", found_label));            // the row answers this receiver
            ctx.emitter.instruction(&format!("jmp {}", next_label));            // another class: next row
            ctx.emitter.label(&subtree_label);
            ctx.emitter.instruction("mov rdi, QWORD PTR [rsp + 16]");           // the receiver object
            ctx.emitter.instruction("mov rsi, rdx");                            // the subtree root's class id
            ctx.emitter.instruction("xor edx, edx");                            // a class, not an interface
            ctx.emitter.instruction("call __rt_exception_matches");             // does the receiver extend the root
            ctx.emitter.instruction("test rax, rax");                           // the matcher's verdict
            ctx.emitter.instruction(&format!("jne {}", found_label));           // the row answers this receiver
            emit_load_row(ctx, "r11")?;
            ctx.emitter.label(&next_label);
            ctx.emitter.instruction("mov r10, QWORD PTR [r11 + 32]");           // the hash the next row must share
            ctx.emitter.instruction(&format!("add r11, {}", ROW_BYTES));        // advance to the next row
            ctx.emitter.instruction(&format!("jmp {}", loop_label));            // keep scanning
        }
    }
    Ok(())
}

/// Branches to the label of the matched row's kind; `kinds` lists `(kind, label)`.
///
/// The last kind needs no compare: every row of the table has one of the listed kinds.
pub(super) fn emit_kind_dispatch(ctx: &mut FunctionContext<'_>, kinds: &[(u64, String)]) -> Result<()> {
    let Some(((_, last_label), rest)) = kinds.split_last() else {
        return Ok(());
    };
    let (row, kind) = match ctx.emitter.target.arch {
        Arch::AArch64 => ("x9", "x10"),
        Arch::X86_64 => ("r11", "r10"),
    };
    emit_load_row(ctx, row)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("ldr {}, [{}, #{}]", kind, row, FLAGS_FIELD)); // the row's flags
            ctx.emitter.instruction(&format!("lsr {}, {}, #8", kind, kind));               // the kind above the flag bits
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("mov {}, QWORD PTR [{} + {}]", kind, row, FLAGS_FIELD)); // the row's flags
            ctx.emitter.instruction(&format!("shr {}, 8", kind));                                    // the kind above the flag bits
        }
    }
    for (id, label) in rest {
        emit_kind_match(ctx.emitter, kind, *id, label);
    }
    abi::emit_jump(ctx.emitter, last_label);
    Ok(())
}

/// Emits one row-kind comparison and its match branch.
///
/// AArch64 `cmp` accepts only a 12-bit immediate. A table with more than 4095 distinct row bodies
/// carries kind ids above that range, and `as` rejects `cmp x10, #4424`; materialize the id in a
/// scratch register instead. The Symfony demo crossed the boundary when a rebuilt container added
/// classes.
fn emit_kind_match(emitter: &mut Emitter, kind: &str, id: u64, label: &str) {
    match emitter.target.arch {
        Arch::AArch64 => {
            if id <= 4095 {
                emitter.instruction(&format!("cmp {}, #{}", kind, id));         // is this the kind
            } else {
                let scratch = abi::tertiary_scratch_reg(emitter);
                abi::emit_load_int_immediate(emitter, scratch, id as i64);      // materialize the out-of-range kind id
                emitter.instruction(&format!("cmp {}, {}", kind, scratch));     // is this the kind
            }
            emitter.instruction(&format!("b.eq {}", label));                    // run its body
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("cmp {}, {}", kind, id));              // is this the kind
            emitter.instruction(&format!("je {}", label));                      // run its body
        }
    }
}

/// Loads a word of the matched row into `dest`, through `scratch` for the row address.
pub(super) fn emit_load_row_field(
    ctx: &mut FunctionContext<'_>,
    dest: &str,
    scratch: &str,
    field: usize,
) -> Result<()> {
    emit_load_row(ctx, scratch)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => ctx.emitter.instruction(&format!("ldr {}, [{}, #{}]", dest, scratch, field)), // the row's field
        Arch::X86_64 => ctx.emitter.instruction(&format!("mov {}, QWORD PTR [{} + {}]", dest, scratch, field)), // the row's field
    }
    Ok(())
}

/// Emits the scan of a table of EXACT-class rows sorted by class id.
///
/// The receiver's class is found by a binary search over the `row_count` rows (the table the
/// inline ladders searched by class id too), and only that class's rows are looked at: a class-only
/// row answers at once, a named row answers when the hash of its name is the runtime name's and the
/// bytes are equal, so `__rt_str_eq` is only called for a probable match. Control continues at
/// `found_label` with the matched row in the row cell, or at `miss_label`.
pub(super) fn emit_row_scan_by_class(
    ctx: &mut FunctionContext<'_>,
    table: &str,
    row_count: usize,
    found_label: &str,
    miss_label: &str,
) -> Result<()> {
    let hash_loop = ctx.next_label("dyn_row_hash");
    let hashed = ctx.next_label("dyn_row_hashed");
    let search = ctx.next_label("dyn_row_search");
    let upper = ctx.next_label("dyn_row_upper");
    let searched = ctx.next_label("dyn_row_searched");
    let loop_label = ctx.next_label("dyn_row_loop");
    let next_label = ctx.next_label("dyn_row_next");
    let named_label = ctx.next_label("dyn_row_named");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("ldr x1, [sp]");                            // the runtime name's bytes
            ctx.emitter.instruction("ldr x2, [sp, #8]");                        // the runtime name's length
            ctx.emitter.instruction("mov x14, #0");                             // the running hash
            ctx.emitter.instruction("mov x6, #31");                             // the hash multiplier
            ctx.emitter.instruction(&format!("cbz x2, {}", hashed));            // an empty name hashes to zero
            ctx.emitter.label(&hash_loop);
            ctx.emitter.instruction("ldrb w5, [x1], #1");                       // the next name byte
            ctx.emitter.instruction("madd x14, x14, x6, x5");                   // hash = hash * 31 + byte
            ctx.emitter.instruction("subs x2, x2, #1");                         // one byte fewer
            ctx.emitter.instruction(&format!("b.ne {}", hash_loop));            // hash every byte
            ctx.emitter.label(&hashed);
            ctx.emitter.instruction("ldr x12, [sp, #16]");                      // the receiver object
            ctx.emitter.instruction("ldr x12, [x12]");                          // its class id
            abi::emit_symbol_address(ctx.emitter, "x13", table);
            ctx.emitter.instruction("mov x10, #0");                             // lower bound of the search
            abi::emit_load_int_immediate(ctx.emitter, "x11", row_count as i64); // upper bound of the search
            ctx.emitter.label(&search);
            ctx.emitter.instruction("cmp x10, x11");                            // is the range empty
            ctx.emitter.instruction(&format!("b.hs {}", searched));             // the first row of the class (or the end) is found
            ctx.emitter.instruction("add x15, x10, x11");                       // sum of the bounds
            ctx.emitter.instruction("lsr x15, x15, #1");                        // the middle row
            ctx.emitter.instruction("add x9, x13, x15, lsl #6");                // its address
            ctx.emitter.instruction("ldr x9, [x9, #16]");                       // its class id
            ctx.emitter.instruction("cmp x9, x12");                             // below the receiver's class?
            ctx.emitter.instruction(&format!("b.hs {}", upper));                // not below: the class starts at or before the middle
            ctx.emitter.instruction("add x10, x15, #1");                        // below: search the rows after the middle
            ctx.emitter.instruction(&format!("b {}", search));                  // continue the search
            ctx.emitter.label(&upper);
            ctx.emitter.instruction("mov x11, x15");                            // search the rows up to the middle
            ctx.emitter.instruction(&format!("b {}", search));                  // continue the search
            ctx.emitter.label(&searched);
            ctx.emitter.instruction("add x9, x13, x10, lsl #6");                // the first row of the class
            ctx.emitter.label(&loop_label);
            ctx.emitter.instruction("ldr x3, [x9]");                            // the row's name pointer
            ctx.emitter.instruction(&format!("cbz x3, {}", miss_label));        // the zero row ends the table
            ctx.emitter.instruction("ldr x15, [x9, #16]");                      // the row's class id
            ctx.emitter.instruction("cmp x15, x12");                            // still the receiver's class?
            ctx.emitter.instruction(&format!("b.ne {}", miss_label));           // the class's rows are exhausted
            ctx.emitter.instruction("ldr x15, [x9, #24]");                      // the row's flags
            ctx.emitter.instruction(&format!("tbz x15, #1, {}", named_label));  // a named row compares its name
            emit_store_row(ctx, "x9")?;
            ctx.emitter.instruction(&format!("b {}", found_label));             // a class-only row answers every other name
            ctx.emitter.label(&named_label);
            ctx.emitter.instruction("ldr x15, [x9, #32]");                      // the row's name hash
            ctx.emitter.instruction("cmp x15, x14");                            // the runtime name's hash?
            ctx.emitter.instruction(&format!("b.ne {}", next_label));           // another name: next row
            ctx.emitter.instruction("ldr x4, [x9, #8]");                        // the row's name length
            ctx.emitter.instruction("ldr x2, [sp, #8]");                        // the runtime name's length
            emit_store_row(ctx, "x9")?;
            ctx.emitter.instruction("ldr x1, [sp]");                            // the runtime name's bytes
            ctx.emitter.instruction("bl __rt_str_eq");                          // compare the bytes
            emit_load_row(ctx, "x9")?;
            ctx.emitter.instruction(&format!("cbnz x0, {}", found_label));      // the row answers this receiver
            ctx.emitter.instruction("ldr x14, [x9, #32]");                      // the hash is the call's survivor: the row's own
            ctx.emitter.instruction("ldr x12, [sp, #16]");                      // the receiver object
            ctx.emitter.instruction("ldr x12, [x12]");                          // its class id again
            ctx.emitter.label(&next_label);
            ctx.emitter.instruction(&format!("add x9, x9, #{}", ROW_BYTES));    // advance to the next row of the class
            ctx.emitter.instruction(&format!("b {}", loop_label));              // keep scanning
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rsi, QWORD PTR [rsp]");                // the runtime name's bytes
            ctx.emitter.instruction("mov rcx, QWORD PTR [rsp + 8]");            // the runtime name's length
            ctx.emitter.instruction("xor r10d, r10d");                          // the running hash
            ctx.emitter.instruction("test rcx, rcx");                           // an empty name hashes to zero
            ctx.emitter.instruction(&format!("je {}", hashed));                 // nothing to hash
            ctx.emitter.label(&hash_loop);
            ctx.emitter.instruction("movzx edx, BYTE PTR [rsi]");               // the next name byte
            ctx.emitter.instruction("imul r10, r10, 31");                       // hash * 31
            ctx.emitter.instruction("add r10, rdx");                            // + byte
            ctx.emitter.instruction("inc rsi");                                 // advance
            ctx.emitter.instruction("dec rcx");                                 // one byte fewer
            ctx.emitter.instruction(&format!("jne {}", hash_loop));             // hash every byte
            ctx.emitter.label(&hashed);
            ctx.emitter.instruction("mov rdi, QWORD PTR [rsp + 16]");           // the receiver object
            ctx.emitter.instruction("mov rdi, QWORD PTR [rdi]");                // its class id
            abi::emit_symbol_address(ctx.emitter, "r8", table);
            ctx.emitter.instruction("xor r9d, r9d");                            // lower bound of the search
            abi::emit_load_int_immediate(ctx.emitter, "rsi", row_count as i64); // upper bound of the search
            ctx.emitter.label(&search);
            ctx.emitter.instruction("cmp r9, rsi");                             // is the range empty
            ctx.emitter.instruction(&format!("jae {}", searched));              // the first row of the class (or the end) is found
            ctx.emitter.instruction("lea rax, [r9 + rsi]");                     // sum of the bounds
            ctx.emitter.instruction("shr rax, 1");                              // the middle row
            ctx.emitter.instruction("mov rdx, rax");                            // copy the middle index
            ctx.emitter.instruction("shl rdx, 6");                              // its byte offset
            ctx.emitter.instruction("add rdx, r8");                             // its address
            ctx.emitter.instruction("mov rdx, QWORD PTR [rdx + 16]");           // its class id
            ctx.emitter.instruction("cmp rdx, rdi");                            // below the receiver's class?
            ctx.emitter.instruction(&format!("jae {}", upper));                 // not below: the class starts at or before the middle
            ctx.emitter.instruction("lea r9, [rax + 1]");                       // below: search the rows after the middle
            ctx.emitter.instruction(&format!("jmp {}", search));                // continue the search
            ctx.emitter.label(&upper);
            ctx.emitter.instruction("mov rsi, rax");                            // search the rows up to the middle
            ctx.emitter.instruction(&format!("jmp {}", search));                // continue the search
            ctx.emitter.label(&searched);
            ctx.emitter.instruction("mov r11, r9");                             // the first row of the class
            ctx.emitter.instruction("shl r11, 6");                              // as a byte offset
            ctx.emitter.instruction("add r11, r8");                             // as an address
            ctx.emitter.label(&loop_label);
            ctx.emitter.instruction("mov rdx, QWORD PTR [r11]");                // the row's name pointer
            ctx.emitter.instruction("test rdx, rdx");                           // the zero row ends the table
            ctx.emitter.instruction(&format!("je {}", miss_label));             // no row matched
            ctx.emitter.instruction("mov rax, QWORD PTR [r11 + 16]");           // the row's class id
            ctx.emitter.instruction("cmp rax, rdi");                            // still the receiver's class?
            ctx.emitter.instruction(&format!("jne {}", miss_label));            // the class's rows are exhausted
            ctx.emitter.instruction("test QWORD PTR [r11 + 24], 2");            // a class-only row answers every other name
            ctx.emitter.instruction(&format!("je {}", named_label));            // a named row compares its name
            emit_store_row(ctx, "r11")?;
            ctx.emitter.instruction(&format!("jmp {}", found_label));           // the class-only row answers
            ctx.emitter.label(&named_label);
            ctx.emitter.instruction("cmp QWORD PTR [r11 + 32], r10");           // the runtime name's hash?
            ctx.emitter.instruction(&format!("jne {}", next_label));            // another name: next row
            ctx.emitter.instruction("mov rcx, QWORD PTR [r11 + 8]");            // the row's name length
            ctx.emitter.instruction("mov rsi, QWORD PTR [rsp + 8]");            // the runtime name's length
            emit_store_row(ctx, "r11")?;
            ctx.emitter.instruction("mov rdi, QWORD PTR [rsp]");                // the runtime name's bytes
            ctx.emitter.instruction("call __rt_str_eq");                        // compare the bytes
            emit_load_row(ctx, "r11")?;
            ctx.emitter.instruction("test rax, rax");                           // did the bytes match
            ctx.emitter.instruction(&format!("jne {}", found_label));           // the row answers this receiver
            ctx.emitter.instruction("mov r10, QWORD PTR [r11 + 32]");           // the hash is the call's survivor: the row's own
            ctx.emitter.instruction("mov rdi, QWORD PTR [rsp + 16]");           // the receiver object
            ctx.emitter.instruction("mov rdi, QWORD PTR [rdi]");                // its class id again
            ctx.emitter.label(&next_label);
            ctx.emitter.instruction(&format!("add r11, {}", ROW_BYTES));        // advance to the next row of the class
            ctx.emitter.instruction(&format!("jmp {}", loop_label));            // keep scanning
        }
    }
    Ok(())
}

/// Emits php's `Warning: Undefined property: <Class>::$<name>` for a table row's shared body.
///
/// The ladder's block is still stacked (runtime name at `[sp]`, receiver at `[sp + 16]`), so the
/// receiver's runtime class and the name come from the run time and one body serves every row.
pub(super) fn emit_row_undefined_property_warning(ctx: &mut FunctionContext<'_>) {
    let target = ctx.emitter.target;
    super::dynamic_property_read_entry::emit_property_warning_fragment(ctx, b"Warning: Undefined property: ", false);
    let result_reg = abi::int_result_reg(ctx.emitter);
    abi::emit_load_temporary_stack_slot(ctx.emitter, result_reg, 16);
    super::super::runtime_class_messages::emit_runtime_class_name_to_string_result(ctx, result_reg, "object");
    if target.arch == Arch::X86_64 {
        abi::emit_reg_move(ctx.emitter, "rdi", "rax");
        abi::emit_reg_move(ctx.emitter, "rsi", "rdx");
    }
    abi::emit_call_label(ctx.emitter, "__rt_diag_warning_fragment");
    super::dynamic_property_read_entry::emit_property_warning_fragment(ctx, b"::$", false);
    let (name_ptr, name_len) = match target.arch {
        Arch::AArch64 => ("x1", "x2"),
        Arch::X86_64 => ("rdi", "rsi"),
    };
    abi::emit_load_temporary_stack_slot(ctx.emitter, name_ptr, 0);
    abi::emit_load_temporary_stack_slot(ctx.emitter, name_len, 8);
    abi::emit_call_label(ctx.emitter, "__rt_diag_warning_fragment");
    super::dynamic_property_read_entry::emit_property_warning_fragment(ctx, b"\n", true);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen::platform::{Arch, Platform, Target};

    /// A row kind above the AArch64 `cmp` immediate range is loaded into the scratch register,
    /// while a small kind keeps the compact immediate form.
    #[test]
    fn large_row_kind_ids_use_a_scratch_register_on_aarch64() {
        let target = Target::new(Platform::Linux, Arch::AArch64);
        let mut large = Emitter::new(target);
        emit_kind_match(&mut large, "x10", 4424, "Llarge");
        let asm = large.output();
        assert!(asm.contains("cmp x10, x11"), "{asm}");
        assert!(!asm.contains("cmp x10, #4424"), "{asm}");

        let mut small = Emitter::new(target);
        emit_kind_match(&mut small, "x10", 17, "Lsmall");
        let asm = small.output();
        assert!(asm.contains("cmp x10, #17"), "{asm}");
    }

    /// x86_64 accepts the same kind id as an immediate, so it keeps the single compare.
    #[test]
    fn large_row_kind_ids_stay_immediate_on_x86_64() {
        let target = Target::new(Platform::Linux, Arch::X86_64);
        let mut emitter = Emitter::new(target);
        emit_kind_match(&mut emitter, "r10", 4424, "Llarge");
        let asm = emitter.output();
        assert!(asm.contains("cmp r10, 4424"), "{asm}");
        assert!(!asm.contains("cmp r10, rcx"), "{asm}");
    }
}

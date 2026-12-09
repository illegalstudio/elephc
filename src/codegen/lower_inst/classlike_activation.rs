//! Purpose:
//! Lowers explicit compiled interface activation events into request-local cells.
//!
//! Called from:
//! - `crate::codegen::lower_inst::lower_instruction()` for `Op::ClassLikeActivate`.
//!
//! Key details:
//! - A second activation of the same interface is php's compile-time fatal
//!   `Cannot redeclare interface X (previously declared in F:L)`: it ends the program and no
//!   `catch` sees it, so it is not lowered as a throwable.

use super::*;

/// Marks a compiled interface as declared for this request, or stops the program with php's
/// redeclaration fatal when an earlier activation already declared it.
///
/// A source the autoload pass spliced in only raises the cell (see the body comment). The fatal
/// names the declaration's file and line, which is both the "previously declared" location and
/// the location of the failing declaration, as php reports it.
pub(super) fn lower_classlike_activate(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let Some(Immediate::ClassLikeActivation(activation)) = &inst.immediate else {
        return Err(CodegenIrError::invalid_module(
            "class_like_activate requires typed declaration identity",
        ));
    };
    let (source, kind, name) = (&activation.source, &activation.kind, &activation.name);
    let noun = match kind {
        crate::parser::ast::ClassLikeKind::Class => "class",
        crate::parser::ast::ClassLikeKind::Interface => "interface",
        crate::parser::ast::ClassLikeKind::Trait => "trait",
        crate::parser::ast::ClassLikeKind::Enum => "enum",
        crate::parser::ast::ClassLikeKind::Function => "function",
    };
    let name = ctx
        .module
        .data
        .strings
        .get(name.as_raw() as usize)
        .ok_or_else(|| CodegenIrError::missing_entry("data string", name.as_raw()))?;
    let cell = crate::names::classlike_activation_symbol(*kind, name);
    ctx.data.add_comm(cell.clone(), 8);
    // A declaration the compiler carries but nothing has included yet: the cell exists and stays
    // clear, and the include that reaches the file raises it (`compiled_include`).
    if activation.starts_inactive {
        return Ok(());
    }
    let unit = ctx.module.source_catalog().and_then(|catalog| catalog.get(*source));
    // A source the autoload pass spliced in stands for the AUTOLOADER's inclusion, which php
    // performs at most once and only while the symbol is missing. When something dynamic asked
    // first, the interpreter already raised this cell as it skipped that include
    // (`__elephc_eval_source_activate`), so finding it raised here is that same single load.
    let autoloaded =
        unit.is_some_and(|unit| ctx.module.preincluded_sources.contains(&unit.canonical_path));
    let closure = crate::codegen::classlike_activation::activation_closure_cells(
        ctx.module, *kind, name,
    );
    if autoloaded {
        let value = abi::temp_int_reg(ctx.emitter.target);
        abi::emit_load_int_immediate(ctx.emitter, value, 1);
        for cell in &closure {
            ctx.data.add_comm(cell.clone(), 8);
            abi::emit_store_reg_to_symbol(ctx.emitter, value, cell, 0);
        }
        return Ok(());
    }
    let location = unit.map(|unit| {
        let line = inst.span.map_or(0, |span| span.line);
        (unit.canonical_path.display().to_string(), line)
    });
    // php names a function with its parameter list marker.
    let shown = if *kind == crate::parser::ast::ClassLikeKind::Function { format!("{name}()") } else { name.clone() };
    let name = &shown;
    let message = match location {
        Some((file, line)) => format!(
            "Fatal error: Cannot redeclare {noun} {name} (previously declared in {file}:{line}) in {file} on line {line}\n"
        ),
        None => format!("Fatal error: Cannot redeclare {noun} {name}\n"),
    };

    let active = ctx.next_label("classlike_activate_already_active");
    let done = ctx.next_label("classlike_activate_done");
    let value = abi::temp_int_reg(ctx.emitter.target);
    abi::emit_load_symbol_to_reg(ctx.emitter, value, &cell, 0);
    // The early event (dummy site) is php-src binding a class while compiling its file: a bind
    // that fails because the name is taken is silent, and the declaration statement is where the
    // redeclaration fatals. It raises a clear cell to 2 ("bound early, statement pending") and
    // leaves a raised one alone; the statement event consumes a 2 and fatals on a 1.
    if activation.site == crate::span::Span::dummy() {
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.emitter.instruction(&format!("cbnz {}, {}", value, done));  // already declared: the failed early bind is silent
            }
            Arch::X86_64 => {
                ctx.emitter.instruction(&format!("test {}, {}", value, value)); // is the name already declared?
                ctx.emitter.instruction(&format!("jne {}", done));              // already declared: the failed early bind is silent
            }
        }
        abi::emit_load_int_immediate(ctx.emitter, value, 2);
        abi::emit_store_reg_to_symbol(ctx.emitter, value, &cell, 0);
        ctx.emitter.label(&active);
        ctx.emitter.label(&done);
        return Ok(());
    }
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cmp {}, #1", value));             // a cell at 1 was raised by a completed declaration
            ctx.emitter.instruction(&format!("b.eq {}", active));               // so this is a redeclaration
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("cmp {}, 1", value));              // a cell at 1 was raised by a completed declaration
            ctx.emitter.instruction(&format!("je {}", active));                 // so this is a redeclaration
        }
    }
    abi::emit_load_int_immediate(ctx.emitter, value, 1);
    abi::emit_store_reg_to_symbol(ctx.emitter, value, &cell, 0);
    abi::emit_jump(ctx.emitter, &done);

    ctx.emitter.label(&active);
    super::objects::emit_fatal_message(ctx, message.as_bytes());
    ctx.emitter.label(&done);
    Ok(())
}

/// Lowers `Op::ClassPending`: true when the named compiled class or enum has an activation
/// cell that is still down.
///
/// The name is lowercased and loses a leading backslash, then one hashed lookup finds the cell
/// (`bridge::emit_class_pending_lookup`). A name no event raises -- a class declared up front, an
/// intrinsic -- has a null cell and is not pending. A name with no record at all is true too:
/// php hands it to every registered loader before it fails.
pub(super) fn lower_class_pending(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    const BRIDGE_STACK_BYTES: usize = 16;
    let operand = *inst
        .operands
        .first()
        .ok_or_else(|| CodegenIrError::invalid_module("class_pending requires a name operand"))?;
    let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
    let none = ctx.next_label("class_pending_none");
    let unknown = ctx.next_label("class_pending_unknown");
    let keep = ctx.next_label("class_pending_keep");
    let done = ctx.next_label("class_pending_done");
    abi::emit_reserve_temporary_stack(ctx.emitter, BRIDGE_STACK_BYTES);
    ctx.load_string_value_to_regs(operand, ptr_reg, len_reg)?;
    abi::emit_call_label(ctx.emitter, "__rt_strtolower");
    // `__rt_strtolower` returns an owned copy: keep it to give it back after the lookup.
    match ctx.emitter.target.arch {
        Arch::AArch64 => ctx.emitter.instruction(&format!("str {}, [sp]", ptr_reg)), // the owned lowered copy
        Arch::X86_64 => ctx.emitter.instruction(&format!("mov QWORD PTR [rsp], {}", ptr_reg)), // the owned lowered copy
    }
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cbz {}, {}", len_reg, keep));     // an empty name has no leading backslash
            ctx.emitter.instruction(&format!("ldrb w9, [{}]", ptr_reg));        // first byte of the lowercased name
            ctx.emitter.instruction("cmp w9, #92");                             // is it a backslash?
            ctx.emitter.instruction(&format!("b.ne {}", keep));                 // no: look the name up as it is
            ctx.emitter.instruction(&format!("add {}, {}, #1", ptr_reg, ptr_reg)); // drop the leading backslash
            ctx.emitter.instruction(&format!("sub {}, {}, #1", len_reg, len_reg)); // and one byte of length
            ctx.emitter.label(&keep);
            ctx.emitter.instruction(&format!("mov x0, {}", ptr_reg));           // key pointer argument
            ctx.emitter.instruction(&format!("mov x1, {}", len_reg));           // key length argument
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("test {}, {}", len_reg, len_reg)); // an empty name has no leading backslash
            ctx.emitter.instruction(&format!("jz {}", keep));                   // look the empty name up as it is
            ctx.emitter.instruction(&format!("cmp BYTE PTR [{}], 92", ptr_reg)); // is the first byte a backslash?
            ctx.emitter.instruction(&format!("jne {}", keep));                  // no: look the name up as it is
            ctx.emitter.instruction(&format!("add {}, 1", ptr_reg));            // drop the leading backslash
            ctx.emitter.instruction(&format!("sub {}, 1", len_reg));            // and one byte of length
            ctx.emitter.label(&keep);
            ctx.emitter.instruction(&format!("mov rsi, {}", len_reg));          // key length argument
            ctx.emitter.instruction(&format!("mov rdi, {}", ptr_reg));          // key pointer argument
        }
    }
    abi::emit_call_label(ctx.emitter, crate::codegen::source_units::CLASS_PENDING_LOOKUP);
    let result = abi::int_result_reg(ctx.emitter);
    // The result is the class's record, or 0 for a name no class has (php hands it to the loaders).
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cbz {}, {}", result, unknown));   // no record: the loaders must see this name
            ctx.emitter.instruction(&format!("ldr {}, [{}, #16]", result, result)); // the record's activation cell
            ctx.emitter.instruction(&format!("cbz {}, {}", result, none));      // no cell: declared from the start
            ctx.emitter.instruction(&format!("ldr {}, [{}]", result, result));  // the activation state
            ctx.emitter.instruction(&format!("cmp {}, #0", result));            // still down?
            ctx.emitter.instruction(&format!("cset {}, eq", result));           // pending when the cell is clear
            ctx.emitter.instruction(&format!("b {}", done));                    // answer is in the result register
            ctx.emitter.label(&unknown);
            ctx.emitter.instruction(&format!("mov {}, #1", result));            // unknown name: run the guard
            ctx.emitter.instruction(&format!("b {}", done));                    // answer is in the result register
            ctx.emitter.label(&none);
            ctx.emitter.instruction(&format!("mov {}, #0", result));            // declared: not pending
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("test {}, {}", result, result));   // did the lookup find a record?
            ctx.emitter.instruction(&format!("jz {}", unknown));                // no record: the loaders must see this name
            ctx.emitter.instruction(&format!("mov {}, QWORD PTR [{} + 16]", result, result)); // the record's activation cell
            ctx.emitter.instruction(&format!("test {}, {}", result, result));   // does the class have a cell?
            ctx.emitter.instruction(&format!("jz {}", none));                   // no cell: declared from the start
            ctx.emitter.instruction(&format!("mov {}, QWORD PTR [{}]", result, result)); // the activation state
            ctx.emitter.instruction(&format!("test {}, {}", result, result));   // still down?
            ctx.emitter.instruction("sete al");                                 // pending when the cell is clear
            ctx.emitter.instruction("movzx eax, al");                           // widen the boolean byte
            ctx.emitter.instruction(&format!("jmp {}", done));                  // answer is in the result register
            ctx.emitter.label(&unknown);
            ctx.emitter.instruction("mov eax, 1");                              // unknown name: run the guard
            ctx.emitter.instruction(&format!("jmp {}", done));                  // answer is in the result register
            ctx.emitter.label(&none);
            ctx.emitter.instruction("xor eax, eax");                            // declared: not pending
        }
    }
    ctx.emitter.label(&done);
    // Give the lowered copy back; the answer waits in the second stack slot.
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("str {}, [sp, #8]", result));      // keep the answer across the release
            ctx.emitter.instruction("ldr x0, [sp]");                            // the owned lowered copy
            ctx.emitter.instruction("bl __rt_decref_any");                      // give it back
            ctx.emitter.instruction(&format!("ldr {}, [sp, #8]", result));      // restore the answer
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("mov QWORD PTR [rsp + 8], {}", result)); // keep the answer across the release
            ctx.emitter.instruction("mov rax, QWORD PTR [rsp]");                // the owned lowered copy
            ctx.emitter.instruction("call __rt_decref_any");                    // give it back
            ctx.emitter.instruction(&format!("mov {}, QWORD PTR [rsp + 8]", result)); // restore the answer
        }
    }
    abi::emit_release_temporary_stack(ctx.emitter, BRIDGE_STACK_BYTES);
    store_if_result(ctx, inst)
}

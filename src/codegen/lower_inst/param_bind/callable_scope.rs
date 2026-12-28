//! Purpose:
//! Lets a `callable` parameter bind a value naming a non-public method the callee's class can
//! call, which the public `is_callable` lookup refuses.
//!
//! Called from:
//! - `param_bind::bind_table()`, which stores the scope's methods in the binding table.
//! - `param_bind::emit_callable_member()`, inside the module's binding routine.
//!
//! Key details:
//! - The probe must accept whatever the callee's own entry check accepts: a wrong refusal here
//!   would be final. A class NAME receiver is therefore matched by method name alone (it may
//!   be an alias or `self`), and a virtual call counts the classes overriding the method.
//! - Anything else is refused here, so PHP's parameter order decides which error is raised.

use crate::codegen::abi;
use crate::codegen::context::FunctionContext;
use crate::codegen::platform::Arch;
use crate::codegen_support::data_section::DataWord;
use crate::ir::Module;
use crate::parser::ast::Visibility;
use crate::types::param_binding::{ParamBindSpec, ANY_CLASS_SCOPE};

use super::{emit_tag_branch, LOW, HIGH, NAME, NAME_LEN, RECEIVER, TABLE};

/// The row cursor and the rows left; the class-member test that also uses them has ended.
use super::{CLASS as ROW, REMAINING as ROWS};

/// Byte offset of the scope's method table address in a binding table.
const SCOPE_METHODS: usize = 24;
/// Bytes of one method row: receiver class id, method name pointer, name length.
const METHOD_ROW: i64 = 24;
/// `RECEIVER` of a class name, whose method is matched by name alone.
const BY_NAME: i64 = -1;
/// `RECEIVER` of a callable string, which names a method only after a colon.
const BY_STRING: i64 = -2;

/// Returns the binding table word addressing the methods only the callee's scope can call, or
/// zero when there are none.
pub(super) fn scope_methods_word(ctx: &mut FunctionContext<'_>, spec: &ParamBindSpec) -> DataWord {
    let methods = spec.scope.as_deref().map_or_else(Vec::new, |scope| scope_methods(ctx.module, scope));
    if methods.is_empty() {
        return DataWord::U64(0);
    }
    let mut words = vec![DataWord::U64(methods.len() as u64)];
    for (class_id, method) in methods {
        let (name, len) = ctx.data.add_string(method.as_bytes());
        words.extend([DataWord::U64(class_id), DataWord::Symbol(name), DataWord::U64(len as u64)]);
    }
    DataWord::Symbol(ctx.data.add_words(words))
}

/// Lists `(receiver class id, method)` for every non-public method the callee `scope` can call.
///
/// `Class::method` also counts the descendants that override it, since the call may dispatch to
/// one of them; `Class` alone is exact.
fn scope_methods(module: &Module, scope: &str) -> Vec<(u64, String)> {
    let (class, method) = scope.split_once("::").unwrap_or((scope, ""));
    let key = crate::names::php_symbol_key(method);
    // A closure's class is unknown, and an interface names none: any class may be the scope.
    let known = scope != ANY_CLASS_SCOPE && module.class_infos.contains_key(class);
    let scopes = module
        .class_infos
        .iter()
        .filter(|(name, info)| {
            !known
                || name.as_str() == class
                || info.method_impl_classes.get(&key).or_else(|| info.static_method_impl_classes.get(&key))
                    == Some(*name)
                    && ancestry(module, name).iter().any(|ancestor| ancestor == class)
        })
        .map(|(name, _)| name.as_str())
        .collect::<Vec<_>>();
    let roots = scopes.iter().filter_map(|class| ancestry(module, class).pop()).collect::<Vec<_>>();
    let visible = |visibility: Option<&Visibility>, declaring: &str| match visibility {
        Some(Visibility::Private) => scopes.contains(&declaring),
        Some(Visibility::Protected) => {
            ancestry(module, declaring).pop().is_some_and(|root| roots.contains(&root))
        }
        _ => false,
    };
    let mut methods = std::collections::BTreeSet::new();
    for (receiver, info) in &module.class_infos {
        // An ancestor's private method is callable from that ancestor even when shadowed.
        for class in ancestry(module, receiver) {
            let Some(owner) = module.class_infos.get(&class) else { continue };
            let tables = [
                (&owner.method_visibilities, &owner.method_declaring_classes),
                (&owner.static_method_visibilities, &owner.static_method_declaring_classes),
            ];
            for (visibilities, declaring) in tables {
                for (method, visibility) in visibilities {
                    let declaring = declaring.get(method).map_or(class.as_str(), String::as_str);
                    if visible(Some(visibility), declaring) {
                        methods.insert((info.class_id, method.clone()));
                    }
                }
            }
        }
    }
    methods.into_iter().collect()
}

/// Returns `class` followed by its ancestors, the root class last.
fn ancestry(module: &Module, class: &str) -> Vec<String> {
    let mut chain = vec![class.to_string()];
    while let Some(parent) = module.class_infos.get(chain.last().unwrap()).and_then(|info| info.parent.clone()) {
        if chain.contains(&parent) {
            break;
        }
        chain.push(parent);
    }
    chain
}

/// Accepts the value in the routine's frame when it names a method of the table's scope, and
/// jumps to `skip` for every other value.
pub(super) fn emit_scope_method_probe(ctx: &mut FunctionContext<'_>, accept: &str, skip: &str) {
    let scan = ctx.next_label("bind_param_scope_methods");
    let array = ctx.next_label("bind_param_scope_array");
    let (cursor, rows) = (abi::symbol_scratch_reg(ctx.emitter), abi::secondary_scratch_reg(ctx.emitter));
    abi::load_at_offset(ctx.emitter, cursor, TABLE);
    abi::emit_load_from_address(ctx.emitter, cursor, cursor, SCOPE_METHODS);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cbz {cursor}, {skip}"));          // the callee's scope adds no method
            ctx.emitter.instruction(&format!("ldr {rows}, [{cursor}], #8"));    // read the method count and step to the first row
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("test {cursor}, {cursor}"));       // does the callee's scope add methods?
            ctx.emitter.instruction(&format!("jz {skip}"));                     // the public verdict stands without them
            ctx.emitter.instruction(&format!("mov {rows}, QWORD PTR [{cursor}]")); // read the method count
            ctx.emitter.instruction(&format!("add {cursor}, 8"));               // step to the first row
        }
    }
    abi::store_at_offset(ctx.emitter, cursor, ROW);
    abi::store_at_offset(ctx.emitter, rows, ROWS);
    emit_tag_branch(ctx, 4, true, &array);
    emit_tag_branch(ctx, 1, false, skip);
    // -- a string names a method after its colon --
    abi::load_at_offset(ctx.emitter, cursor, LOW);
    abi::load_at_offset(ctx.emitter, rows, HIGH);
    store_method_name(ctx, cursor, rows);
    store_receiver(ctx, BY_STRING);
    abi::emit_jump(ctx.emitter, &scan);
    ctx.emitter.label(&array);
    emit_array_members(ctx, &scan, skip);
    ctx.emitter.label(&scan);
    emit_method_scan(ctx, accept, skip);
}

/// Saves the method name held in a pointer and a length register.
fn store_method_name(ctx: &mut FunctionContext<'_>, pointer: &str, length: &str) {
    abi::store_at_offset(ctx.emitter, pointer, NAME);
    abi::store_at_offset(ctx.emitter, length, NAME_LEN);
}

/// Saves a receiver marker (`BY_NAME` or `BY_STRING`).
fn store_receiver(ctx: &mut FunctionContext<'_>, marker: i64) {
    let scratch = abi::symbol_scratch_reg(ctx.emitter);
    abi::emit_load_int_immediate(ctx.emitter, scratch, marker);
    abi::store_at_offset(ctx.emitter, scratch, RECEIVER);
}

/// Reads the receiver and the method name of a `[receiver, method]` array, then jumps to
/// `scan`; any other shape goes to `skip`.
fn emit_array_members(ctx: &mut FunctionContext<'_>, scan: &str, skip: &str) {
    let boxed = ctx.next_label("bind_param_scope_boxed");
    let object = ctx.next_label("bind_param_scope_object");
    let method = ctx.next_label("bind_param_scope_method");
    let (base, scratch) = (abi::symbol_scratch_reg(ctx.emitter), abi::secondary_scratch_reg(ctx.emitter));
    abi::load_at_offset(ctx.emitter, base, LOW);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cbz {base}, {skip}"));            // a null array names no method
            ctx.emitter.instruction(&format!("ldr {scratch}, [{base}]"));       // load the element count
            ctx.emitter.instruction(&format!("cmp {scratch}, #2"));             // only [receiver, method] can be callable
            ctx.emitter.instruction(&format!("b.ne {skip}"));                   // another length names no method
            ctx.emitter.instruction(&format!("ldrb w10, [{base}, #-7]"));       // load the slot representation byte
            ctx.emitter.instruction("and w10, w10, #0x7f");                     // drop its ownership flag
            ctx.emitter.instruction("cmp w10, #7");                             // do the slots hold boxed cells?
            ctx.emitter.instruction(&format!("b.eq {boxed}"));                  // unwrap them
            ctx.emitter.instruction("cmp w10, #1");                             // do the slots hold strings?
            ctx.emitter.instruction(&format!("b.ne {skip}"));                   // no other slot can name a method
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("test {base}, {base}"));           // is there an array?
            ctx.emitter.instruction(&format!("jz {skip}"));                     // a null array names no method
            ctx.emitter.instruction(&format!("cmp QWORD PTR [{base}], 2"));     // only [receiver, method] can be callable
            ctx.emitter.instruction(&format!("jne {skip}"));                    // another length names no method
            ctx.emitter.instruction(&format!("movzx {scratch}d, BYTE PTR [{base} - 7]")); // load the slot representation byte
            ctx.emitter.instruction(&format!("and {scratch}, 0x7f"));           // drop its ownership flag
            ctx.emitter.instruction(&format!("cmp {scratch}, 7"));              // do the slots hold boxed cells?
            ctx.emitter.instruction(&format!("je {boxed}"));                    // unwrap them
            ctx.emitter.instruction(&format!("cmp {scratch}, 1"));              // do the slots hold strings?
            ctx.emitter.instruction(&format!("jne {skip}"));                    // no other slot can name a method
        }
    }
    // -- two strings: a class name and a method name --
    abi::emit_load_from_address(ctx.emitter, scratch, base, 48);
    abi::emit_load_from_address(ctx.emitter, base, base, 40);
    store_method_name(ctx, base, scratch);
    store_receiver(ctx, BY_NAME);
    abi::emit_jump(ctx.emitter, scan);
    // -- boxed slots: the receiver is an object or a class name --
    ctx.emitter.label(&boxed);
    let low = emit_unbox_slot(ctx, 24);
    emit_result_tag_branch(ctx, 6, true, &object);
    emit_result_tag_branch(ctx, 1, false, skip);
    store_receiver(ctx, BY_NAME);
    abi::emit_jump(ctx.emitter, &method);
    ctx.emitter.label(&object);
    abi::emit_load_from_address(ctx.emitter, base, low, 0);
    abi::store_at_offset(ctx.emitter, base, RECEIVER);
    ctx.emitter.label(&method);
    let low = emit_unbox_slot(ctx, 32);
    emit_result_tag_branch(ctx, 1, false, skip);
    let high = match ctx.emitter.target.arch {
        Arch::AArch64 => "x2",
        Arch::X86_64 => "rdx",
    };
    store_method_name(ctx, low, high);
}

/// Unboxes the array slot at `offset` and returns the register holding the payload's low word;
/// the tag is in the integer result register.
fn emit_unbox_slot(ctx: &mut FunctionContext<'_>, offset: usize) -> &'static str {
    let base = abi::symbol_scratch_reg(ctx.emitter);
    let result = abi::int_result_reg(ctx.emitter);
    abi::load_at_offset(ctx.emitter, base, LOW);
    abi::emit_load_from_address(ctx.emitter, result, base, offset);
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    match ctx.emitter.target.arch {
        Arch::AArch64 => "x1",
        Arch::X86_64 => "rdi",
    }
}

/// Branches to `label` when the tag in the integer result register equals `tag`, or differs
/// from it when `equal` is false.
fn emit_result_tag_branch(ctx: &mut FunctionContext<'_>, tag: i64, equal: bool, label: &str) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            let condition = if equal { "eq" } else { "ne" };
            ctx.emitter.instruction(&format!("cmp x0, #{tag}"));                // compare the slot's runtime tag
            ctx.emitter.instruction(&format!("b.{condition} {label}"));         // select the path for this kind of slot
        }
        Arch::X86_64 => {
            let jump = if equal { "je" } else { "jne" };
            ctx.emitter.instruction(&format!("cmp rax, {tag}"));                // compare the slot's runtime tag
            ctx.emitter.instruction(&format!("{jump} {label}"));                // select the path for this kind of slot
        }
    }
}

/// Compares the saved method name with every row the receiver selects.
///
/// `parent::m` and `Class::m` name `m`, so a row matches the end of the name after a colon too.
fn emit_method_scan(ctx: &mut FunctionContext<'_>, accept: &str, skip: &str) {
    let next = ctx.next_label("bind_param_scope_next");
    let advance = ctx.next_label("bind_param_scope_advance");
    let named = ctx.next_label("bind_param_scope_named");
    let whole = ctx.next_label("bind_param_scope_whole");
    let compare = ctx.next_label("bind_param_scope_compare");
    let (row, scratch) = (abi::symbol_scratch_reg(ctx.emitter), abi::secondary_scratch_reg(ctx.emitter));
    ctx.emitter.label(&next);
    abi::load_at_offset(ctx.emitter, scratch, ROWS);
    abi::load_at_offset(ctx.emitter, row, ROW);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cbz {scratch}, {skip}"));         // no row left: the scope calls no such method
            abi::load_at_offset(ctx.emitter, "x11", RECEIVER);
            ctx.emitter.instruction(&format!("tbnz x11, #63, {named}"));        // a class name is matched by method alone
            ctx.emitter.instruction(&format!("ldr {scratch}, [{row}]"));        // load the row's receiver class
            ctx.emitter.instruction(&format!("cmp x11, {scratch}"));            // is it the object's class?
            ctx.emitter.instruction(&format!("b.ne {advance}"));                // try the next row otherwise
            ctx.emitter.label(&named);
            abi::load_at_offset(ctx.emitter, "x1", NAME);
            abi::load_at_offset(ctx.emitter, "x2", NAME_LEN);
            ctx.emitter.instruction(&format!("ldp x3, x4, [{row}, #8]"));       // load the row's method name
            ctx.emitter.instruction("subs x2, x2, x4");                         // bytes before the matching tail
            ctx.emitter.instruction(&format!("b.lo {advance}"));                // the name is shorter than the method
            ctx.emitter.instruction(&format!("b.eq {whole}"));                  // the whole name must match
            ctx.emitter.instruction("add x1, x1, x2");                          // step to the tail
            ctx.emitter.instruction("ldurb w5, [x1, #-1]");                     // load the byte before it
            ctx.emitter.instruction("cmp w5, #58");                             // is it a colon?
            ctx.emitter.instruction(&format!("b.eq {compare}"));                // the tail is a method name
            ctx.emitter.instruction(&format!("b {advance}"));                   // the tail is part of a longer name
            ctx.emitter.label(&whole);
            ctx.emitter.instruction("cmn x11, #2");                             // is the value a string without a class?
            ctx.emitter.instruction(&format!("b.eq {advance}"));                // it names a function, not a method
            ctx.emitter.label(&compare);
            ctx.emitter.instruction("mov x2, x4");                              // compare as many bytes as the method has
            abi::emit_call_label(ctx.emitter, "__rt_strcasecmp");
            ctx.emitter.instruction(&format!("cbz x0, {accept}"));              // the callee's scope can call this method
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("test {scratch}, {scratch}"));     // are there rows left?
            ctx.emitter.instruction(&format!("jz {skip}"));                     // the scope calls no such method
            abi::load_at_offset(ctx.emitter, "r9", RECEIVER);
            ctx.emitter.instruction("test r9, r9");                             // is the receiver an object?
            ctx.emitter.instruction(&format!("js {named}"));                    // a class name is matched by method alone
            ctx.emitter.instruction(&format!("cmp r9, QWORD PTR [{row}]"));     // is the row for the object's class?
            ctx.emitter.instruction(&format!("jne {advance}"));                 // try the next row otherwise
            ctx.emitter.label(&named);
            abi::load_at_offset(ctx.emitter, "rdi", NAME);
            abi::load_at_offset(ctx.emitter, "rsi", NAME_LEN);
            ctx.emitter.instruction(&format!("mov rdx, QWORD PTR [{row} + 8]")); // load the row's method name
            ctx.emitter.instruction(&format!("mov rcx, QWORD PTR [{row} + 16]")); // and its length
            ctx.emitter.instruction("sub rsi, rcx");                            // bytes before the matching tail
            ctx.emitter.instruction(&format!("jb {advance}"));                  // the name is shorter than the method
            ctx.emitter.instruction(&format!("je {whole}"));                    // the whole name must match
            ctx.emitter.instruction("add rdi, rsi");                            // step to the tail
            ctx.emitter.instruction("cmp BYTE PTR [rdi - 1], 58");              // is the byte before it a colon?
            ctx.emitter.instruction(&format!("je {compare}"));                  // the tail is a method name
            ctx.emitter.instruction(&format!("jmp {advance}"));                 // the tail is part of a longer name
            ctx.emitter.label(&whole);
            ctx.emitter.instruction(&format!("cmp r9, {BY_STRING}"));           // is the value a string without a class?
            ctx.emitter.instruction(&format!("je {advance}"));                  // it names a function, not a method
            ctx.emitter.label(&compare);
            ctx.emitter.instruction("mov rsi, rcx");                            // compare as many bytes as the method has
            abi::emit_call_label(ctx.emitter, "__rt_strcasecmp");
            ctx.emitter.instruction("test rax, rax");                           // do the names match?
            ctx.emitter.instruction(&format!("jz {accept}"));                   // the callee's scope can call this method
        }
    }
    ctx.emitter.label(&advance);
    abi::load_at_offset(ctx.emitter, row, ROW);
    abi::load_at_offset(ctx.emitter, scratch, ROWS);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("add {row}, {row}, #{METHOD_ROW}")); // address the next row
            ctx.emitter.instruction(&format!("sub {scratch}, {scratch}, #1"));  // one row fewer to compare
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("add {row}, {METHOD_ROW}"));       // address the next row
            ctx.emitter.instruction(&format!("sub {scratch}, 1"));              // one row fewer to compare
        }
    }
    abi::store_at_offset(ctx.emitter, row, ROW);
    abi::store_at_offset(ctx.emitter, scratch, ROWS);
    abi::emit_jump(ctx.emitter, &next);
}

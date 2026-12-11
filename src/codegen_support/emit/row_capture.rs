//! Purpose:
//! Turns the straight-line `load context, set argument registers, call register function` groups
//! of the eval native inventory into rows of a data table that one shared runtime routine walks.
//! The emitters keep writing ordinary instructions; this module recognizes a complete group, rolls
//! its text back and records the group as a row instead.
//!
//! Called from:
//! - `crate::codegen::eval_inventory_helper` brackets the inventory body with `begin_row_capture`
//!   and `end_row_capture`.
//! - `crate::codegen_support::abi` (`emit_symbol_address`, `emit_load_int_immediate`,
//!   `emit_load_symbol_to_reg`, `emit_call_label`) report to the capture while one is active.
//!
//! Key details:
//! - A group is accepted only when every byte emitted between its first operation and its call
//!   came from a reported operation, the context handle is loaded into argument register 0 from
//!   the capture symbol and every other operation fills a distinct argument register 1..=5.
//!   Anything else leaves the already emitted text untouched, so the capture can only ever
//!   shrink output, never change what a group does.
//! - A group must also start at a clean point, so an unreported instruction emitted before its
//!   first operation (a `mov` into an argument register from a callee-saved or float register, a
//!   stack-passed argument) cannot be dropped. Clean points are the start of the capture and the
//!   end of any emitted call (a call clobbers every argument register); comments, blank lines and
//!   labels written at a clean point keep it clean, but a label is never a clean point by itself
//!   because a jump or fall-through can reach it with argument registers set. The clean point only
//!   advances through text the `Emitter` writes through `comment`, `blank`, `label` and the call
//!   helpers, so every other kind of text is unclean by default. Out-of-line and detached scopes swap the emitter's buffer, so the capture ignores
//!   everything written inside them.
//! - Rows keep source order. A run of adjacent accepted groups becomes one call of
//!   `__rt_eval_register_rows`; foreign text between two groups ends the run in place, so later
//!   registrations still observe earlier ones exactly as the straight-line code did.
//! - A row is `[function address, operand 1..5]`, six words, so the routine always loads five
//!   operands; callees ignore the registers they do not declare.

use crate::codegen_support::abi;
use crate::codegen_support::data_section::{DataSection, DataWord};

use super::Emitter;

/// Routine that walks a table of register-call rows.
pub(crate) const EVAL_REGISTER_ROWS_ROUTINE: &str = "__rt_eval_register_rows";
/// Words in one row: the callee address and five operands.
pub(crate) const EVAL_REGISTER_ROW_WORDS: usize = 6;
/// Substring every registration function symbol contains.
const REGISTER_SYMBOL_MARKER: &str = "__elephc_eval_register_";

/// One reported operand of a candidate group.
#[derive(Clone, Debug)]
enum Operand {
    /// The context handle loaded into this argument register.
    Context(usize),
    /// A symbol address loaded into this argument register.
    Symbol(usize, String),
    /// An integer immediate loaded into this argument register.
    Int(usize, i64),
}

/// One accepted group: the callee symbol and its five operand words.
struct Row {
    callee: String,
    words: [DataWord; 5],
}

/// Capture state while the inventory body is emitted.
pub(crate) struct RowCapture {
    context_symbol: String,
    ops: Vec<Operand>,
    depth: usize,
    group_start: usize,
    last_end: usize,
    /// Buffer offset of the latest clean point: a place where no argument register can hold a
    /// value set up by text that was not reported. A group may fold only if it starts here.
    clean_pos: usize,
    /// Open out-of-line/detached scopes: while any is open `buf` is a different buffer, so every
    /// offset recorded here is meaningless and no hook may read or update the capture.
    suspended: usize,
    run_mark: usize,
    run: Vec<Row>,
    runs: Vec<Vec<Row>>,
}

impl Emitter {
    /// Starts capturing register-call groups that load their context from `context_symbol`.
    pub(crate) fn begin_row_capture(&mut self, context_symbol: &str) {
        let start = self.buf.len();
        self.row_capture = Some(RowCapture {
            context_symbol: context_symbol.to_string(),
            ops: Vec::new(),
            depth: 0,
            group_start: 0,
            last_end: 0,
            clean_pos: start,
            suspended: 0,
            run_mark: 0,
            run: Vec::new(),
            runs: Vec::new(),
        });
    }

    /// Marks the start of one reported operation, dropping a group whose text is no longer contiguous.
    pub(crate) fn row_capture_enter(&mut self) {
        let len = self.buf.len();
        if let Some(capture) = self.row_capture.as_mut().filter(|capture| capture.suspended == 0) {
            capture.depth += 1;
            // Helpers that call other reported helpers only count at their outermost level.
            if capture.depth == 1 && (capture.ops.is_empty() || len != capture.last_end) {
                capture.ops.clear();
                capture.group_start = len;
            }
        }
    }

    /// Records the operation just emitted into an argument register.
    pub(crate) fn row_capture_symbol_load(&mut self, reg: &str, symbol: &str, byte_offset: usize) {
        let target = self.target;
        let len = self.buf.len();
        if let Some(capture) = self.row_capture.as_mut().filter(|capture| capture.suspended == 0) {
            let index = (0..6).find(|index| abi::int_arg_reg_name(target, *index) == reg);
            capture.depth = capture.depth.saturating_sub(1);
            if capture.depth > 0 {
                return;
            }
            capture.last_end = len;
            match index {
                Some(0) if symbol == capture.context_symbol && byte_offset == 0 => {
                    capture.ops.push(Operand::Context(0));
                }
                _ => capture.ops.clear(),
            }
        }
    }

    /// Records a symbol address or integer immediate loaded into `reg`.
    pub(crate) fn row_capture_value(&mut self, reg: &str, symbol: Option<&str>, value: i64) {
        let target = self.target;
        let len = self.buf.len();
        if let Some(capture) = self.row_capture.as_mut().filter(|capture| capture.suspended == 0) {
            let index = (1..6).find(|index| abi::int_arg_reg_name(target, *index) == reg);
            capture.depth = capture.depth.saturating_sub(1);
            if capture.depth > 0 {
                return;
            }
            capture.last_end = len;
            match index {
                Some(index) => capture.ops.push(match symbol {
                    Some(symbol) => Operand::Symbol(index, symbol.to_string()),
                    None => Operand::Int(index, value),
                }),
                None => capture.ops.clear(),
            }
        }
    }

    /// Notes that the emitter swapped its buffer for an out-of-line or detached scope.
    pub(crate) fn row_capture_scope_opened(&mut self) {
        if let Some(capture) = self.row_capture.as_mut() {
            capture.suspended += 1;
        }
    }

    /// Notes that the emitter restored the buffer the capture was recording.
    pub(crate) fn row_capture_scope_closed(&mut self) {
        if let Some(capture) = self.row_capture.as_mut() {
            capture.suspended = capture.suspended.saturating_sub(1);
        }
    }

    /// Advances the clean point past inert text (comment, blank line or label) just written at
    /// `before`, but only when the clean point sat exactly there: any other text emitted since
    /// the clean point keeps it where it is, so the position stays unclean until the next call
    /// or label.
    pub(crate) fn row_capture_inert_text(&mut self, before: usize) {
        let len = self.buf.len();
        if let Some(capture) = self.row_capture.as_mut().filter(|capture| capture.suspended == 0) {
            if capture.clean_pos == before && capture.depth == 0 {
                capture.clean_pos = len;
            }
        }
    }

    /// Marks the position right after an emitted call as a clean point. A call clobbers every
    /// argument register, so nothing written before it can feed the next call. A label is not one:
    /// it can be reached by a jump or by fall-through with argument registers already set.
    pub(crate) fn row_capture_clean_point(&mut self) {
        let len = self.buf.len();
        if let Some(capture) = self.row_capture.as_mut().filter(|capture| capture.suspended == 0) {
            capture.clean_pos = len;
        }
    }

    /// Drops the group being captured, so the call that follows is emitted as written.
    pub(crate) fn row_capture_reject_group(&mut self) {
        if let Some(capture) = self.row_capture.as_mut().filter(|capture| capture.suspended == 0) {
            capture.ops.clear();
        }
    }

    /// Offers a call to the capture; returns true when it was folded into a row and must not be emitted.
    pub(crate) fn row_capture_call(&mut self, label: &str) -> bool {
        let len = self.buf.len();
        let Some(capture) = self.row_capture.as_mut().filter(|capture| capture.suspended == 0) else {
            return false;
        };
        let ops = std::mem::take(&mut capture.ops);
        if !label.contains(REGISTER_SYMBOL_MARKER) || len != capture.last_end {
            return false;
        }
        // Text before the first operation that is not a clean point could have set an argument
        // register the group never reports; the row would pass 0 for it.
        if capture.group_start != capture.clean_pos {
            return false;
        }
        let mut words: [Option<DataWord>; 5] = [None, None, None, None, None];
        if !matches!(ops.first(), Some(Operand::Context(0))) {
            return false;
        }
        for op in &ops[1..] {
            let (index, word) = match op {
                Operand::Symbol(index, symbol) => (*index, DataWord::Symbol(symbol.clone())),
                Operand::Int(index, value) => (*index, DataWord::U64(*value as u64)),
                Operand::Context(_) => return false,
            };
            if words[index - 1].replace(word).is_some() {
                return false;
            }
        }
        let row = Row {
            callee: label.to_string(),
            words: words.map(|word| word.unwrap_or(DataWord::U64(0))),
        };
        let mut start = capture.group_start;
        if !capture.run.is_empty() && start != capture.run_mark {
            // Foreign text separates this group from the previous run: close that run in place.
            let marker = format!("    @@ROWRUN{}@@\n", capture.runs.len());
            capture.runs.push(std::mem::take(&mut capture.run));
            self.buf.insert_str(capture.run_mark, &marker);
            start += marker.len();
        }
        self.buf.truncate(start);
        if capture.run.is_empty() {
            capture.run_mark = start;
        }
        capture.run.push(row);
        capture.last_end = start;
        // The folded call stands where the group began, which is a clean point again.
        capture.clean_pos = start;
        true
    }

    /// Ends the capture, replacing every recorded run with a call of the shared row routine.
    pub(crate) fn end_row_capture(&mut self, data: &mut DataSection) {
        let Some(mut capture) = self.row_capture.take() else {
            return;
        };
        if !capture.run.is_empty() {
            let marker = format!("    @@ROWRUN{}@@\n", capture.runs.len());
            capture.runs.push(std::mem::take(&mut capture.run));
            self.buf.insert_str(capture.run_mark, &marker);
        }
        for (index, run) in capture.runs.iter().enumerate() {
            let mut words = Vec::with_capacity(run.len() * EVAL_REGISTER_ROW_WORDS);
            for row in run {
                words.push(DataWord::Symbol(row.callee.clone()));
                words.extend(row.words.iter().cloned());
            }
            let table = data.add_words_dense(words);
            let saved = std::mem::take(&mut self.buf);
            let target = self.target;
            abi::emit_load_symbol_to_reg(self, abi::int_arg_reg_name(target, 0), &capture.context_symbol, 0);
            abi::emit_symbol_address(self, abi::int_arg_reg_name(target, 1), &table);
            abi::emit_load_int_immediate(self, abi::int_arg_reg_name(target, 2), run.len() as i64);
            abi::emit_call_label(self, EVAL_REGISTER_ROWS_ROUTINE);
            let text = std::mem::replace(&mut self.buf, saved);
            self.buf = self.buf.replacen(&format!("    @@ROWRUN{}@@\n", index), &text, 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    const CONTEXT: &str = "_ctx_symbol";
    const CALLEE: &str = "___elephc_eval_register_native_demo";

    /// Emits one `ctx, symbol, int, int, call` registration group the way the inventory emitters do.
    fn group(emitter: &mut Emitter, symbol: &str, first: i64, second: i64) {
        let target = emitter.target;
        abi::emit_load_symbol_to_reg(emitter, abi::int_arg_reg_name(target, 0), CONTEXT, 0);
        abi::emit_symbol_address(emitter, abi::int_arg_reg_name(target, 1), symbol);
        abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(target, 2), first);
        abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(target, 3), second);
        abi::emit_call_label(emitter, CALLEE);
    }

    /// Adjacent groups fold into one row run; foreign text splits runs in place; a checked call
    /// and a group with a stray instruction stay as written. Checked on all five targets.
    #[test]
    fn register_groups_become_rows_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let mut data = DataSection::new();
            let mut emitter = Emitter::new(target);
            emitter.begin_row_capture(CONTEXT);
            group(&mut emitter, "_str_a", 1, 2);
            group(&mut emitter, "_str_b", 3, 4);
            emitter.comment("foreign text ends the run");
            group(&mut emitter, "_str_c", 5, 6);
            // A stray instruction between the operands keeps the whole group inline.
            abi::emit_load_symbol_to_reg(&mut emitter, abi::int_arg_reg_name(target, 0), CONTEXT, 0);
            emitter.comment("not an operand");
            abi::emit_load_int_immediate(&mut emitter, abi::int_arg_reg_name(target, 2), 7);
            abi::emit_call_label(&mut emitter, CALLEE);
            // A checked call is never folded.
            abi::emit_load_symbol_to_reg(&mut emitter, abi::int_arg_reg_name(target, 0), CONTEXT, 0);
            abi::emit_call_label_checked(&mut emitter, CALLEE);
            emitter.end_row_capture(&mut data);
            let asm = emitter.output();
            assert_eq!(asm.matches(EVAL_REGISTER_ROWS_ROUTINE).count(), 2, "{name}: two runs\n{asm}");
            assert_eq!(asm.matches(CALLEE).count(), 2, "{name}: stray and checked calls stay inline\n{asm}");
            let table = data.emit(target);
            assert_eq!(table.matches(CALLEE).count(), 3, "{name}: three rows\n{table}");
            let first_run = asm.find(EVAL_REGISTER_ROWS_ROUTINE).unwrap();
            let foreign = asm.find("foreign text").unwrap();
            let second_run = asm.rfind(EVAL_REGISTER_ROWS_ROUTINE).unwrap();
            assert!(first_run < foreign && foreign < second_run, "{name}: runs keep source order");
        }
    }

    /// Runs `body` on a fresh capture and returns the assembly plus the data table, per target.
    fn capture_on_every_target(body: impl Fn(&mut Emitter, Target)) -> Vec<(&'static str, String, String)> {
        let mut out = Vec::new();
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let mut data = DataSection::new();
            let mut emitter = Emitter::new(target);
            emitter.begin_row_capture(CONTEXT);
            body(&mut emitter, target);
            emitter.end_row_capture(&mut data);
            out.push((name, emitter.output(), data.emit(target)));
        }
        out
    }

    /// An unreported instruction that sets an argument register before the context load keeps the
    /// group inline, so the value it set is still passed. Checked on all five targets.
    #[test]
    fn unreported_argument_setup_before_the_context_load_keeps_the_group_inline() {
        for (name, asm, table) in capture_on_every_target(|emitter, target| {
            group(emitter, "_str_a", 1, 2);
            let reg = abi::int_arg_reg_name(target, 4);
            emitter.instruction(&format!("mov {reg}, 9"));                      // sets an argument register without reporting it
            group(emitter, "_str_b", 3, 4);
        }) {
            assert_eq!(asm.matches(CALLEE).count(), 1, "{name}: the dirty group stays inline\n{asm}");
            assert_eq!(asm.matches(EVAL_REGISTER_ROWS_ROUTINE).count(), 1, "{name}: the clean group folds\n{asm}");
            assert!(asm.contains("mov"), "{name}: the unreported setup is kept\n{asm}");
            assert_eq!(table.matches(CALLEE).count(), 1, "{name}: one row\n{table}");
        }
    }

    /// Comments, blank lines and labels between two groups are clean text: both groups fold.
    #[test]
    fn inert_text_between_groups_keeps_them_foldable() {
        for (name, asm, table) in capture_on_every_target(|emitter, _target| {
            group(emitter, "_str_a", 1, 2);
            emitter.comment("note");
            emitter.blank();
            emitter.label("some_label");
            group(emitter, "_str_b", 3, 4);
        }) {
            assert_eq!(asm.matches(CALLEE).count(), 0, "{name}: no group stays inline\n{asm}");
            assert_eq!(table.matches(CALLEE).count(), 2, "{name}: two rows\n{table}");
            assert!(asm.contains("some_label:"), "{name}: the label is kept\n{asm}");
        }
    }

    /// Text written inside an out-of-line scope (a different buffer) neither moves the clean point
    /// nor lets a group fold from a stale offset: groups on both sides of the scope still fold.
    #[test]
    fn out_of_line_scope_does_not_disturb_the_clean_point() {
        for (name, asm, table) in capture_on_every_target(|emitter, _target| {
            group(emitter, "_str_a", 1, 2);
            let scope = emitter.begin_out_of_line();
            emitter.comment("body of a thunk written out of line");
            abi::emit_call_label(emitter, "_thunk_callee");
            emitter.end_out_of_line(scope);
            group(emitter, "_str_b", 3, 4);
        }) {
            assert_eq!(asm.matches(CALLEE).count(), 0, "{name}: both groups fold\n{asm}");
            assert_eq!(table.matches(CALLEE).count(), 2, "{name}: two rows\n{table}");
            assert!(asm.contains("_thunk_callee"), "{name}: the thunk call is kept\n{asm}");
        }
    }

    /// A label is not a clean point: control can reach it with argument registers already set, so
    /// a group that follows unreported text and a label stays inline.
    #[test]
    fn group_after_a_label_behind_unreported_text_stays_inline() {
        for (name, asm, table) in capture_on_every_target(|emitter, _target| {
            emitter.instruction("nop");                                         // unrelated instruction before the label
            emitter.label("merge_point");
            group(emitter, "_str_a", 1, 2);
        }) {
            assert_eq!(asm.matches(CALLEE).count(), 1, "{name}: the group stays inline\n{asm}");
            assert_eq!(table.matches(CALLEE).count(), 0, "{name}: no row\n{table}");
        }
    }

    /// A group right after an unrelated, unfolded call folds: the call clobbered every argument
    /// register, so the instructions before it cannot feed the group.
    #[test]
    fn group_after_an_unrelated_call_folds() {
        for (name, asm, table) in capture_on_every_target(|emitter, target| {
            let reg = abi::int_arg_reg_name(target, 4);
            emitter.instruction(&format!("mov {reg}, 9"));                      // argument setup for the unrelated call
            abi::emit_call_label(emitter, "_unrelated_callee");
            group(emitter, "_str_a", 1, 2);
        }) {
            assert_eq!(asm.matches(CALLEE).count(), 0, "{name}: the group folds\n{asm}");
            assert_eq!(asm.matches("_unrelated_callee").count(), 1, "{name}: the unrelated call is kept\n{asm}");
            assert_eq!(table.matches(CALLEE).count(), 1, "{name}: one row\n{table}");
        }
    }
}

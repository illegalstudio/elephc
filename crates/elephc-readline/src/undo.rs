//! Purpose:
//! GNU Readline's undo list (`rl_undo_list`), shared by the line editor and by the
//! history entries that keep the undo list of a line edited on them (`HIST_ENTRY.data`).
//!
//! Called from:
//! - `crate::editor`, which records each change and undoes them (`undo`, `revert-line`,
//!   repeated `yank-last-arg`, the end of a line).
//! - `crate::history`, which stores a list with each entry.
//!
//! Key details:
//! - A list is a chain of steps, newest first, and the editor and the history entries
//!   hold pointers into the same chains. Their identity, not their content, decides
//!   whether a line still matches its history entry, as GNU compares `rl_undo_list`
//!   with `entry->data`.
//! - A step keeps the line before it and the point GNU's inverse operations leave when
//!   it is undone: the start of an insertion, the end of a deletion, and for a group (a
//!   command made of several changes) the result of undoing its first change.
//! - A lone insertion (GNU's bare `UNDO_INSERT`) grows when one more byte is inserted
//!   at its end, up to 20 bytes, as `rl_insert_text` does. Such a step stays the same
//!   list, so a history entry that holds it still matches the line after the growth.

use std::cell::Cell;
use std::rc::Rc;

/// An undo list: its newest step, or `None` when it is empty.
pub type UndoList = Option<Rc<UndoStep>>;

/// One step of an undo list.
#[derive(Debug)]
pub struct UndoStep {
    /// The line before the step.
    line: Vec<u8>,
    /// The point after undoing the step.
    point: usize,
    /// For a lone insertion, the inserted range; its end grows with later bytes.
    insert: Option<(usize, Cell<usize>)>,
    next: UndoList,
}

impl UndoStep {
    /// The line undoing this step gives back, and where it leaves the point.
    pub fn undone(&self) -> (&[u8], usize) {
        (&self.line, self.point)
    }

    /// The rest of the list once this step is undone.
    pub fn next(&self) -> &UndoList {
        &self.next
    }
}

/// Whether `a` and `b` are the same list, as GNU compares the `rl_undo_list` pointers.
pub fn same(a: &UndoList, b: &UndoList) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => Rc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    }
}

/// Whether `list` starts with `step`.
pub fn starts_with(list: &UndoList, step: &Rc<UndoStep>) -> bool {
    list.as_ref().is_some_and(|head| Rc::ptr_eq(head, step))
}

/// Records a change to `line` on `list`: undoing it gives `line` back with the point at
/// `point`.
pub fn record(list: &mut UndoList, line: &[u8], point: usize) {
    let next = list.take();
    *list = Some(Rc::new(UndoStep { line: line.to_vec(), point, insert: None, next }));
}

/// Records inserting `len` bytes at `at` into `line` (the line before the insertion),
/// as GNU's `rl_insert_text` does: one byte inserted at the end of a lone insertion of
/// fewer than 20 bytes extends it; anything else starts a step.
pub fn record_insert(list: &mut UndoList, line: &[u8], at: usize, len: usize) {
    if len == 0 {
        return;
    }
    if len == 1 {
        if let Some((start, end)) = list.as_ref().and_then(|step| step.insert.as_ref()) {
            if end.get() == at && at - start < 20 {
                end.set(at + 1);
                return;
            }
        }
    }
    let next = list.take();
    let insert = Some((at, Cell::new(at + len)));
    *list = Some(Rc::new(UndoStep { line: line.to_vec(), point: at, insert, next }));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Single bytes typed at the end of a lone insertion join it, up to 20 bytes.
    #[test]
    fn single_bytes_join_a_lone_insertion_up_to_twenty() {
        let mut list = None;
        let mut line = Vec::new();
        for _ in 0..25 {
            record_insert(&mut list, &line, line.len(), 1);
            line.push(b'a');
        }
        let newest = list.clone().expect("recorded");
        assert_eq!(newest.undone(), (&b"aaaaaaaaaaaaaaaaaaaa"[..], 20));
        let oldest = newest.next().clone().expect("two steps");
        assert_eq!(oldest.undone(), (&b""[..], 0));
        assert!(oldest.next().is_none());
    }

    /// Several bytes at once, or a byte away from the end, start a new step; a group
    /// never grows.
    #[test]
    fn other_insertions_start_a_step() {
        let mut list = None;
        record_insert(&mut list, b"", 0, 2);
        let first = list.clone();
        record_insert(&mut list, b"ab", 0, 1);
        assert!(!same(&list, &first));
        let mut grouped = None;
        record(&mut grouped, b"x", 1);
        let group = grouped.clone();
        record_insert(&mut grouped, b"x", 1, 1);
        assert!(!same(&grouped, &group));
    }

    /// A step that grows stays the same list.
    #[test]
    fn a_growing_step_keeps_its_identity() {
        let mut list = None;
        record_insert(&mut list, b"two", 3, 1);
        let stored = list.clone();
        record_insert(&mut list, b"twoX", 4, 1);
        assert!(same(&list, &stored));
        assert!(!same(&list, &None));
    }
}

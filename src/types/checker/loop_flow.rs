//! Purpose:
//! Keeps loop and switch control exits separate from fall-through local read views.
//!
//! Called from:
//! - Statement checking for loops, switches, break, continue, and finally blocks.
//!
//! Key details:
//! - Target depths include switches; each function-like scope owns its own stack.
//! - Edge snapshots retain physical storage even when a read has a narrower guard view.

use crate::parser::ast::Expr;
use crate::span::Span;
use crate::types::{PhpType, TypeEnv};
use std::collections::HashSet;

use super::inference::{ConditionalFlow, FlowSnapshot};
use super::loop_overflow::OverflowDirections;
use super::Checker;

/// Accumulated states for one loop or switch target at its PHP break/continue depth.
pub(super) struct LoopFlowFrame {
    depth: usize,
    flow: ConditionalFlow,
    breaks: Vec<FlowSnapshot>,
    continues: Vec<FlowSnapshot>,
    normal: Option<FlowSnapshot>,
    rebound: HashSet<String>,
    pub(super) is_loop: bool,
    backedge_can_exit: bool,
    /// `(name, span)` of every variable read while this loop was being checked, including the
    /// reads merged from its pre-scan (the loop stabilizer walks the body before the frame
    /// opens). A `?int &$v` binding inside the loop refuses the local when one of these reads
    /// precedes the call: the read is lowered with the pre-call concrete type but executes again
    /// after the callee's write-back.
    reads: Vec<(String, Span)>,
    /// `(name, span)` of every `?int &$v` binding accepted inside this loop, merged the same way.
    pub(super) tagged_ref_accepts: Vec<(String, Span)>,
}

/// One entry of the body-wide loop event log: a variable read, an accepted `?int &$v` binding, or
/// a completed store: of a value that may be `null`, or of any value with the type a raw scalar
/// local would need to hold it, and of integer arithmetic with where it may overflow. The last two
/// end with the type the local has after the store, or `None` when only some paths make the store
/// and the types after it may not say so.
pub(crate) enum LoopEvent {
    Read(String, Span),
    TaggedRefAccept(String, Span),
    NullStore(String),
    ScalarStore(String, PhpType, Option<PhpType>),
    OverflowStore(String, OverflowDirections, Option<PhpType>),
}

/// Returns whether a stored value of flow type `ty` may be `null`.
pub(crate) fn type_may_be_null(ty: &PhpType) -> bool {
    match ty {
        PhpType::Void | PhpType::Mixed | PhpType::TaggedScalar => true,
        PhpType::Union(members) => members.contains(&PhpType::Void),
        _ => false,
    }
}

impl LoopFlowFrame {
    /// Reports whether a `break` leaves this target without evaluating its condition again.
    pub(super) fn has_breaks(&self) -> bool {
        !self.breaks.is_empty()
    }
}

impl Checker {
    /// Opens a loop target before checking its body and update expressions.
    pub(super) fn begin_loop_flow(&mut self, flow: ConditionalFlow, entry_is_exit: bool, backedge_can_exit: bool) {
        self.begin_control_target(flow, true, entry_is_exit, backedge_can_exit);
    }

    /// Opens a switch target whose level-one continue has switch-break semantics.
    pub(super) fn begin_switch_flow(&mut self, flow: ConditionalFlow, entry_is_exit: bool) {
        self.begin_control_target(flow, false, entry_is_exit, false);
    }

    /// Shares PHP target depths while retaining each construct's exit semantics.
    fn begin_control_target(&mut self, mut flow: ConditionalFlow, is_loop: bool, entry_is_exit: bool, backedge_can_exit: bool) {
        if !entry_is_exit { self.exclude_target_entry_exit(&mut flow); }
        self.break_continue_depth += 1;
        self.loop_flow_frames.push(LoopFlowFrame { depth: self.break_continue_depth,
            flow, breaks: Vec::new(), continues: Vec::new(), normal: None, rebound: HashSet::new(), is_loop, backedge_can_exit, reads: Vec::new(), tagged_ref_accepts: Vec::new() });
    }

    /// Records one variable read in the event log and in the innermost active loop frame.
    ///
    /// Called from `record_local_value_read` for each inferred variable read. The log keeps the
    /// source-check order so a loop whose stabilizer walked its body before the frame opened can
    /// merge those events afterwards (`merge_loop_pre_scan_events`).
    pub(super) fn record_loop_read(&mut self, name: &str, span: Span) {
        if !span.identifies_a_node() {
            return;
        }
        self.loop_event_log.push(LoopEvent::Read(name.to_string(), span));
        // The innermost LOOP frame (a `switch` arm frame is not a loop and must not capture it).
        if let Some(frame) = self.loop_flow_frames.iter_mut().rev().find(|frame| frame.is_loop) {
            frame.reads.push((name.to_string(), span));
        }
    }

    /// Records one accepted `?int &$v` binding in the event log and the innermost loop frame.
    pub(super) fn record_tagged_ref_accept(&mut self, name: &str, span: Span) {
        if !span.identifies_a_node() {
            return;
        }
        self.loop_event_log.push(LoopEvent::TaggedRefAccept(name.to_string(), span));
        if let Some(frame) = self.loop_flow_frames.iter_mut().rev().find(|frame| frame.is_loop) {
            if !frame.tagged_ref_accepts.iter().any(|(_, s)| *s == span) {
                frame.tagged_ref_accepts.push((name.to_string(), span));
            }
        }
    }

    /// Merges the events recorded since `marker` into the innermost loop frame.
    ///
    /// A loop's stabilizer walks the body (and the `while`/`for` condition) before
    /// `begin_loop_flow`, so those events land in the log only; they are re-evaluated on every
    /// iteration exactly like reads at the top of the body, so they belong to the loop's own sets.
    pub(super) fn merge_loop_pre_scan_events(&mut self, marker: usize) {
        let Some(frame) = self.loop_flow_frames.last_mut() else { return };
        if !frame.is_loop {
            return;
        }
        let start = marker.min(self.loop_event_log.len());
        for event in &self.loop_event_log[start..] {
            match event {
                LoopEvent::Read(name, span) => frame.reads.push((name.clone(), *span)),
                LoopEvent::TaggedRefAccept(name, span) => {
                    if !frame.tagged_ref_accepts.iter().any(|(_, s)| *s == *span) {
                        frame.tagged_ref_accepts.push((name.clone(), *span));
                    }
                }
                LoopEvent::NullStore(_) | LoopEvent::ScalarStore(..)
                | LoopEvent::OverflowStore(..) => {}
            }
        }
    }

    /// Reports whether storing `value`, typed `ty` after guards, may store `null`.
    ///
    /// The `$x = $y` under `if ($y !== null)` cannot. Neither can arithmetic, whose `mixed`
    /// type only stands for a result that may overflow to float.
    pub(in crate::types::checker) fn stored_value_may_be_null(&self, value: &Expr, ty: &PhpType, env: &TypeEnv) -> bool {
        type_may_be_null(ty) && !self.stored_value_shape_is_non_null(value, env, &|_| true, 0)
    }

    /// Logs a completed store of a possibly `null` value into local `name`.
    ///
    /// Every loop whose check spans this point picks the event up in `publish_loop_null_stores`.
    pub(super) fn record_null_store(&mut self, name: &str) {
        self.loop_event_log.push(LoopEvent::NullStore(name.to_string()));
    }

    /// Adds the null stores logged since `marker` to the contract of the loop at `loop_span`.
    ///
    /// `marker` is taken after the loop's stabilizer ran, because the stabilizer types the body
    /// without its guards. The log keeps the events of nested loops, so an enclosing loop sees
    /// them too, while a closure body logs into its own (`enter_local_binding_scope`). The typed
    /// stores of the same span are published with them, so this runs right after the loop's
    /// `publish_loop_flow`, whose back edges they are judged by.
    pub(super) fn publish_loop_null_stores(&mut self, loop_span: Span, marker: usize) {
        self.publish_loop_mixed_entries(loop_span, marker);
        let start = marker.min(self.loop_event_log.len());
        let stored: HashSet<String> = self.loop_event_log[start..]
            .iter()
            .filter_map(|event| match event {
                LoopEvent::NullStore(name) => Some(name.clone()),
                LoopEvent::Read(..) | LoopEvent::TaggedRefAccept(..)
                | LoopEvent::ScalarStore(..) | LoopEvent::OverflowStore(..) => None,
            })
            .collect();
        if stored.is_empty() {
            return;
        }
        // `stabilize_loop_storage` created this entry and filed its span for re-walk cleanup.
        let key = (self.current_loop_storage_scope.clone(), loop_span);
        if let Some(contract) = self.loop_storage_types.get_mut(&key) {
            contract.null_stores.extend(stored);
        }
    }

    /// Reports whether `name` was read strictly before `call_span` inside an enclosing loop.
    ///
    /// `call_arg_spans` holds the argument spans of already accepted `?int &$v` bindings: the
    /// argument expression of a by-reference call is not a value read of the promoted slot, so it
    /// never counts. Only reads textually before the call matter — they are lowered with the
    /// pre-call type yet execute again after an earlier iteration's write-back.
    pub(super) fn loop_read_precedes_call(
        &self,
        name: &str,
        call_span: Span,
        call_arg_spans: &HashSet<Span>,
    ) -> bool {
        self.loop_flow_frames.iter().any(|frame| {
            frame.is_loop
                && frame.reads.iter().any(|(read_name, read_span)| {
                    read_name == name
                        && !call_arg_spans.contains(read_span)
                        && (read_span.line < call_span.line
                            || (read_span.line == call_span.line && read_span.col < call_span.col))
                })
        })
    }

    /// Records a validated loop exit before enclosing guards restore their local views.
    pub(super) fn record_loop_control_exit(&mut self, levels: usize, continuing: bool, env: &TypeEnv) {
        let Some(depth) = self.break_continue_depth.checked_sub(levels).map(|depth| depth + 1) else { return; };
        let Some(index) = self.loop_flow_frames.iter().rposition(|frame| frame.depth == depth) else { return; };
        let edge = self.snapshot_flow_exit(env);
        if continuing && self.loop_flow_frames[index].is_loop { self.loop_flow_frames[index].continues.push(edge); }
        else { self.loop_flow_frames[index].breaks.push(edge); }
    }

    /// Saves the ordinary body back edge only when the body can reach its end.
    pub(super) fn record_loop_body_end(&mut self, env: &TypeEnv, falls_through: bool) {
        let edge = falls_through.then(|| self.snapshot_flow_exit(env));
        self.loop_flow_frames.last_mut().expect("active loop").normal = edge;
    }

    /// Captures the state before another iterator callback, including continue paths.
    pub(super) fn loop_backedge_snapshot(&self) -> Option<FlowSnapshot> {
        let frame = self.loop_flow_frames.last().expect("active loop");
        let edges: Vec<_> = frame.normal.iter().chain(&frame.continues).cloned().collect();
        self.join_flow_snapshots(&edges)
    }

    /// Joins ordinary and continue paths before a for-update or do-while condition.
    pub(super) fn loop_backedge_env(&mut self) -> Option<TypeEnv> {
        let frame = self.loop_flow_frames.last().expect("active loop");
        let edges: Vec<_> = frame.normal.iter().chain(&frame.continues).cloned().collect();
        let joined = self.join_flow_snapshots(&edges)?;
        self.restore_tail_flow_storage(&joined);
        Some(joined.views)
    }

    /// Retains each arm's physical writes while publishing only an actual final fallthrough.
    pub(super) fn record_switch_case_end(&mut self, env: &TypeEnv, reachable: bool) {
        let edge = self.snapshot_flow_exit(env);
        let mut frame = self.loop_flow_frames.pop().expect("active switch");
        self.observe_flow_snapshot(&mut frame.flow, &edge, false);
        if reachable { frame.breaks.push(edge); }
        self.loop_flow_frames.push(frame);
    }

    /// Restores a switch's accepted assignment contracts after selecting the arm's entry reads.
    pub(super) fn restore_switch_assignment_storage(&mut self, env: &TypeEnv) {
        let frame = self.loop_flow_frames.pop().expect("active switch");
        self.restore_accumulated_assignment_storage(&frame.flow, env, &frame.rebound);
        self.loop_flow_frames.push(frame);
    }

    /// Reports whether the code being checked sits inside a `switch` arm.
    ///
    /// Each arm restores the storage the earlier arms accumulated, so a layout change in two
    /// arms would leave the local's storage boxed. Such a change keeps the current layout.
    pub(super) fn inside_switch_arm(&self) -> bool {
        self.loop_flow_frames.iter().any(|frame| !frame.is_loop)
    }

    /// Replaces body back edges with the state after the update or trailing condition.
    pub(super) fn record_loop_tail_end(&mut self, env: &TypeEnv, reachable: bool) {
        let edge = reachable.then(|| self.snapshot_flow_exit(env));
        let frame = self.loop_flow_frames.last_mut().expect("active loop");
        frame.continues.clear();
        frame.normal = edge;
    }

    /// Closes the target before restoring a while condition's temporary guard scope.
    pub(super) fn pop_loop_flow(&mut self) -> LoopFlowFrame {
        self.break_continue_depth -= 1;
        self.loop_flow_frames.pop().expect("active loop")
    }

    /// Publishes loop entry and all reachable exits, including zero-iteration alternatives.
    pub(super) fn publish_loop_flow(&mut self, mut frame: LoopFlowFrame, env: &mut TypeEnv) {
        if frame.is_loop {
            self.note_loop_backedges(frame.normal.iter().chain(&frame.continues).map(|edge| &edge.views));
        }
        for edge in frame.normal.iter().chain(&frame.continues).chain(&frame.breaks) {
            self.observe_flow_snapshot(&mut frame.flow, edge, frame.backedge_can_exit);
        }
        if !frame.backedge_can_exit {
            for edge in &frame.breaks { self.observe_flow_snapshot(&mut frame.flow, edge, true); }
        }
        let read_edges: Vec<_> = frame.breaks.iter().chain(
            frame.normal.iter().chain(&frame.continues).filter(|_| frame.backedge_can_exit),
        ).collect();
        let bound_reads = frame.rebound.iter().filter(|name| !read_edges.is_empty()
            && read_edges.iter().all(|edge| edge.views.contains_key(*name))).map(|name| {
                let read = read_edges.iter().map(|edge| edge.views[name].clone())
                    .reduce(|left, right| self.join_flow_views(&left, &right)).expect("reaching binding");
                (name.clone(), read)
            }).collect();
        self.forget_conditional_bindings(&mut frame.flow, &frame.rebound, &bound_reads);
        self.finish_target_flow(frame.flow, env, frame.is_loop);
    }

    /// Prevents a loop join from reviving metadata belonging to an explicitly ended binding.
    pub(super) fn record_loop_binding_end(&mut self, name: &str) {
        for frame in &mut self.loop_flow_frames { frame.rebound.insert(name.to_string()); }
    }

    /// Marks exits made inside a try/catch so its finally block can update those edges.
    pub(super) fn pending_loop_exit_counts(&self) -> Vec<(usize, usize)> {
        self.loop_flow_frames.iter().map(|frame| (frame.breaks.len(), frame.continues.len())).collect()
    }

    /// Includes paths already leaving the try in the environment its finally body observes.
    pub(super) fn join_pending_finally_inputs(&mut self, counts: &[(usize, usize)], function_exits: &[FlowSnapshot], falls_through: bool, scope: &FlowSnapshot, env: &mut TypeEnv) {
        let mut edges = Vec::new();
        if falls_through { edges.push(self.snapshot_flow_exit(env)); }
        edges.extend_from_slice(function_exits);
        for (frame, (breaks, continues)) in self.loop_flow_frames.iter().zip(counts.iter().copied()) {
            edges.extend(frame.breaks[breaks..].iter().chain(&frame.continues[continues..]).cloned());
        }
        if edges.is_empty() { edges.push(self.snapshot_flow_exit(env)); }
        if let Some(joined) = self.join_scoped_flow_snapshots(&edges, scope) {
            self.restore_tail_flow_storage(&joined);
            *env = joined.views;
        }
    }

    /// Carries finally effects to pending exits; a diverging finally overrides those jumps.
    pub(super) fn apply_finally_to_loop_exits(&mut self, counts: &[(usize, usize)], env: &TypeEnv, diverges: bool) {
        let after = self.snapshot_flow_exit(env);
        for (index, (breaks, continues)) in counts.iter().copied().enumerate() {
            if index >= self.loop_flow_frames.len() { break; }
            if diverges {
                self.loop_flow_frames[index].breaks.truncate(breaks);
                self.loop_flow_frames[index].continues.truncate(continues);
                continue;
            }
            let mut edges = self.loop_flow_frames[index].breaks.split_off(breaks);
            let mut next = self.loop_flow_frames[index].continues.split_off(continues);
            for edge in edges.iter_mut().chain(&mut next) {
                self.join_finally_flow_snapshot(edge, &after);
            }
            self.loop_flow_frames[index].breaks.extend(edges);
            self.loop_flow_frames[index].continues.extend(next);
        }
    }
}

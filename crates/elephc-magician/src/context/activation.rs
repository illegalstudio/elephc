//! Purpose:
//! Saves and restores what the running eval activations pushed, around a fiber switch.
//!
//! Called from:
//! - `crate::interpreter::statements` around `Fiber::suspend()` and around the calls that
//!   start or resume a fiber.
//!
//! Key details:
//! - The context's activation stacks are shared by every fiber, while each fiber is inside its
//!   own calls. Both sides of a switch put their own stacks back when they continue.
//! - As in PHP, a fiber's backtrace goes on into whoever is resuming it now: the frames it
//!   pushed are kept apart and laid back over the resumer's.

use super::reference_metadata::{EvalBacktraceFrame, EvalFunctionArgsFrame, EvalMagicScope};
use super::*;

/// Bookkeeping for the fibers evaluated code is currently running.
#[derive(Default)]
pub(crate) struct EvalFiberFrames {
    /// Frame and boundary counts below each running fiber's own, innermost last.
    floors: Vec<(usize, usize)>,
    /// Whether the next activation is a fiber body, which PHP calls from no source line.
    entering: bool,
}

impl EvalFiberFrames {
    /// Returns whether the activation being pushed is a fiber body, and forgets it.
    pub(super) fn take_entering(&mut self) -> bool {
        std::mem::take(&mut self.entering)
    }
}

/// How many entries one generator body pushed onto each activation stack.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct EvalActivationDepths {
    functions: usize,
    function_args: usize,
    classes: usize,
    called_classes: usize,
    magic: usize,
}

/// Activation stacks of one side of a fiber switch.
pub(crate) struct EvalActivationSnapshot {
    functions: Vec<String>,
    function_args: Vec<EvalBacktraceFrame>,
    backtrace_boundaries: Vec<(usize, EvalBacktraceFrame)>,
    classes: Vec<String>,
    called_classes: Vec<String>,
    magic: Vec<EvalMagicScope>,
    strict_types: bool,
}

impl ElephcEvalContext {
    /// Returns the current length of every activation stack a callable pushes onto.
    pub(crate) fn activation_lengths(&self) -> EvalActivationDepths {
        EvalActivationDepths {
            functions: self.function_stack.len(),
            function_args: self.function_args_stack.len(),
            classes: self.class_stack.len(),
            called_classes: self.called_class_stack.len(),
            magic: self.magic_stack.len(),
        }
    }

    /// Returns how far the stacks have grown since `before`.
    pub(crate) fn activation_depths_since(&self, before: EvalActivationDepths) -> EvalActivationDepths {
        let now = self.activation_lengths();
        EvalActivationDepths {
            functions: now.functions - before.functions,
            function_args: now.function_args - before.function_args,
            classes: now.classes - before.classes,
            called_classes: now.called_classes - before.called_classes,
            magic: now.magic - before.magic,
        }
    }

    /// Runs a `yield`'s suspension with the generator body's own entries taken off the stacks,
    /// and lays them over whatever the next resumer has there.
    ///
    /// The caller gets back the `strict_types` mode it resumed the body with, held in
    /// `resumer_strict_types`, which then records the next resumer's.
    pub(crate) fn yielding<T>(
        &mut self,
        own: EvalActivationDepths,
        resumer_strict_types: &mut bool,
        suspend: impl FnOnce(&mut Self) -> T,
    ) -> T {
        let functions = self.function_stack.split_off(self.function_stack.len().saturating_sub(own.functions));
        let function_args = self
            .function_args_stack
            .split_off(self.function_args_stack.len().saturating_sub(own.function_args));
        let classes = self.class_stack.split_off(self.class_stack.len().saturating_sub(own.classes));
        let called_classes = self
            .called_class_stack
            .split_off(self.called_class_stack.len().saturating_sub(own.called_classes));
        let magic = self.magic_stack.split_off(self.magic_stack.len().saturating_sub(own.magic));
        let strict_types = std::mem::replace(&mut self.strict_types, *resumer_strict_types);
        let result = suspend(self);
        *resumer_strict_types = self.strict_types;
        self.function_stack.extend(functions);
        self.function_args_stack.extend(function_args);
        self.class_stack.extend(classes);
        self.called_class_stack.extend(called_classes);
        self.magic_stack.extend(magic);
        self.strict_types = strict_types;
        result
    }

    /// Copies the activation stacks before control leaves for another fiber.
    fn activation_snapshot(&self) -> EvalActivationSnapshot {
        EvalActivationSnapshot {
            functions: self.function_stack.clone(),
            function_args: self.function_args_stack.clone(),
            backtrace_boundaries: self.eval_backtrace_boundaries.clone(),
            classes: self.class_stack.clone(),
            called_classes: self.called_class_stack.clone(),
            magic: self.magic_stack.clone(),
            strict_types: self.strict_types,
        }
    }

    /// Puts the activation stacks back once control returns.
    fn restore_activation(&mut self, snapshot: EvalActivationSnapshot) {
        self.function_stack = snapshot.functions;
        self.function_args_stack = snapshot.function_args;
        self.eval_backtrace_boundaries = snapshot.backtrace_boundaries;
        self.class_stack = snapshot.classes;
        self.called_class_stack = snapshot.called_classes;
        self.magic_stack = snapshot.magic;
        self.strict_types = snapshot.strict_types;
    }

    /// Records that an evaluated fragment names the superglobal `name`.
    pub(crate) fn record_named_superglobal(&mut self, name: &'static str) {
        self.named_superglobals.insert(name);
    }

    /// Returns whether some evaluated fragment names the superglobal `name`.
    pub(crate) fn names_superglobal(&self, name: &str) -> bool {
        self.named_superglobals.contains(name)
    }

    /// Enters a fiber through `method`, returning what `leave_fiber` needs afterwards.
    ///
    /// `arguments` names each argument by position and must outlive the matching `leave_fiber`.
    pub(crate) fn enter_fiber(&mut self, method: &str, arguments: &ElephcEvalScope, count: usize) -> EvalActivationSnapshot {
        let saved = self.activation_snapshot();
        let (file, line) = self.diagnostic_site();
        let names = (0..count).map(|position| position.to_string()).collect();
        let mut frame = EvalFunctionArgsFrame::new(names, count, Vec::new());
        frame.bind_scope(arguments);
        self.function_args_stack.push(EvalBacktraceFrame::new(
            method.to_string(),
            frame,
            file,
            line,
            Some("Fiber".to_string()),
            None,
            Some("->"),
        ));
        self.fibers.floors.push((self.function_args_stack.len(), self.eval_backtrace_boundaries.len()));
        self.fibers.entering = method == "start";
        saved
    }

    /// Restores the resumer once the fiber it entered has suspended or finished.
    pub(crate) fn leave_fiber(&mut self, saved: EvalActivationSnapshot) {
        self.fibers.floors.pop();
        self.fibers.entering = false;
        self.restore_activation(saved);
    }

    /// Runs `Fiber::suspend()`, laying the fiber's own frames over its next resumer's.
    pub(crate) fn suspending_fiber<T>(&mut self, suspend: impl FnOnce(&mut Self) -> T) -> T {
        let floor = self.fibers.floors.last().copied();
        let mut saved = self.activation_snapshot();
        let result = suspend(self);
        if let Some((frames, boundaries)) = floor {
            let own_frames = saved.function_args.split_off(frames.min(saved.function_args.len()));
            let own_boundaries = saved
                .backtrace_boundaries
                .split_off(boundaries.min(saved.backtrace_boundaries.len()));
            let base = self.function_args_stack.len();
            saved.function_args = self.function_args_stack.clone();
            saved.function_args.extend(own_frames);
            saved.backtrace_boundaries = self.eval_backtrace_boundaries.clone();
            saved.backtrace_boundaries.extend(
                own_boundaries
                    .into_iter()
                    .map(|(position, frame)| (position.saturating_sub(frames) + base, frame)),
            );
        }
        self.restore_activation(saved);
        result
    }
}

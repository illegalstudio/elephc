//! Purpose:
//! Eval registry entry for `exec`, the by-reference call path it shares with `system` and
//! `passthru`, and the shell runner those three and `shell_exec` use.
//!
//! Called from:
//! - `crate::interpreter::expressions::calls`, for source calls.
//! - `crate::interpreter::builtins::registry::dynamic_mutation`, for dynamic calls.
//! - `crate::interpreter::builtins::network_env` by-value dispatch.
//!
//! Key details:
//! - `$output` and `$result_code` are written back after the command ended, `$output` first, as
//!   php-src does: passing one variable for both leaves the exit status in it.
//! - A command that could not be started remains distinct from one that printed nothing.
//! - Only a failed spawn may be retried; a child that started is never executed again.
//! - The command inherits stdin and stderr, as php's `popen()` child does.
//! - The whole output is read before any of it is printed.

use std::ffi::OsStr;
use std::io::{ErrorKind, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::ExitStatusExt;
use std::process::{Command, ExitStatus, Stdio};
use std::time::Duration;

use super::*;

eval_builtin! {
    contract: "exec",
    area: NetworkEnv,
    direct: none,
    values: NetworkEnv,
}

/// The exit status php reports when no process could be started or waited for.
const EVAL_COMMAND_NO_STATUS: i64 = -1;

/// Returns whether a builtin runs a command and writes its exit status back to the caller.
pub(in crate::interpreter) fn eval_command_builtin_name(name: &str) -> bool {
    matches!(name, "exec" | "system" | "passthru")
}

/// Returns the parameter names of one command builtin.
fn eval_command_parameters(name: &str) -> &'static [&'static str] {
    match name {
        "exec" => &["command", "output", "result_code"],
        _ => &["command", "result_code"],
    }
}

/// Evaluates a source call of `exec()`, `system()` or `passthru()` with writable outputs.
pub(in crate::interpreter) fn eval_builtin_command_call(
    name: &str,
    args: &[EvalCallArg],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let modes = CallArgumentModes::for_builtin(name);
    with_eval_call_arguments_with_modes(args, &modes, context, scope, values, |evaluated_args, context, _scope, values| {
        let (bound, _) =
            bind_evaluated_ref_builtin_args(eval_command_parameters(name), &evaluated_args, false)?;
        if bound.iter().skip(1).flatten().any(|output| output.ref_target.is_none()) {
            return Err(EvalStatus::RuntimeFatal);
        }
        eval_command_result(name, &bound, context, values)
    })
}

/// Evaluates a dynamic call, whose outputs may or may not have kept a target to write to.
pub(in crate::interpreter) fn eval_command_call_with_evaluated_args(
    name: &str,
    evaluated_args: &[EvaluatedCallArg],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let (bound, _) =
        bind_evaluated_ref_builtin_args(eval_command_parameters(name), evaluated_args, false)?;
    eval_command_result(name, &bound, context, values)
}

/// Evaluates by-value arguments: the command runs, and php warns that no output can be written.
pub(in crate::interpreter) fn eval_command_values_result(
    name: &str,
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let bound = evaluated_args
        .iter()
        .map(|value| Some(EvaluatedCallArg { evaluation_owner: None, name: None, value: *value, ref_target: None }))
        .collect::<Vec<_>>();
    eval_command_result(name, &bound, context, values)
}

/// Checks the command, runs it, and assigns the outputs that were passed.
fn eval_command_result(
    name: &str,
    bound: &[Option<EvaluatedCallArg>],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    for (index, parameter) in eval_command_parameters(name).iter().enumerate().skip(1) {
        if matches!(bound.get(index), Some(Some(output)) if output.ref_target.is_none()) {
            values.warning(&format!(
                "{name}(): Argument #{} (${parameter}) must be passed by reference, value given",
                index + 1
            ))?;
        }
    }
    let command = required_evaluated_ref_arg(bound, 0)?.value;
    let command = eval_shell_command_bytes(name, command, context, values)?;
    let (lines, result_code) = match name {
        "exec" => (bound.get(1), bound.get(2)),
        _ => (None, bound.get(1)),
    };
    let mut existing = None;
    if let Some(Some(EvaluatedCallArg { value, ref_target: Some(target), evaluation_owner, .. })) = lines {
        if matches!(values.type_tag(*value)?, EVAL_TAG_ARRAY | EVAL_TAG_ASSOC) {
            existing = Some(*value);
        } else {
            // Any other value is replaced, and released, before the command starts, because that
            // can run a destructor. The call's own hold on it must go too.
            let empty = values.array_new(0)?;
            eval_write_direct_ref_target(target, empty, context, values, Some(ScopeCellOwnership::Owned))?;
            if let Some(owner) = evaluation_owner {
                owner.release(context, values)?;
            }
        }
    }
    let outcome = eval_shell_command_output(&command);
    let (result, output, status) = eval_command_outcome_result(name, &command, outcome, values)?;
    if let Some(Some(EvaluatedCallArg { ref_target: Some(target), .. })) = lines {
        let collected = eval_collect_lines(existing, &output, values)?;
        eval_write_direct_ref_target(target, collected, context, values, Some(ScopeCellOwnership::Owned))?;
    }
    if let Some(Some(EvaluatedCallArg { ref_target: Some(target), .. })) = result_code {
        let status = values.int(status)?;
        eval_write_direct_ref_target(target, status, context, values, Some(ScopeCellOwnership::Owned))?;
    }
    Ok(result)
}

/// Prints what the command wrote when the builtin does, and returns the builtin's answer with
/// the output and the exit status. A process that could not be started answers `false`.
pub(in crate::interpreter) fn eval_command_outcome_result(
    name: &str,
    command: &[u8],
    outcome: EvalShellOutcome,
    values: &mut impl RuntimeValueOps,
) -> Result<(RuntimeCellHandle, Vec<u8>, i64), EvalStatus> {
    let (output, status) = match outcome {
        EvalShellOutcome::Ran(output, status) => (output, status),
        EvalShellOutcome::SpawnFailed(_) => {
            let command = String::from_utf8_lossy(command);
            values.warning(&format!("{name}(): Unable to fork [{command}]"))?;
            return Ok((values.bool_value(false)?, Vec::new(), EVAL_COMMAND_NO_STATUS));
        }
    };
    if name != "exec" {
        eval_echo_process_output(&output, values)?;
    }
    let result = match name {
        "passthru" => values.null()?,
        _ => values.string_bytes_value(eval_output_lines(&output).last().unwrap_or_default())?,
    };
    Ok((result, output, status))
}

/// Splits a command's output into lines, each without its trailing white space. Text after the
/// last newline is a line too.
fn eval_output_lines(output: &[u8]) -> impl Iterator<Item = &[u8]> {
    output.split_inclusive(|byte| *byte == b'\n').map(|line| {
        let blank = |byte: &u8| matches!(byte, b' ' | 9..=13);
        let kept = line.iter().rposition(|byte| !blank(byte)).map_or(0, |last| last + 1);
        &line[..kept]
    })
}

/// Builds the new `$output`: the array it held, or an empty one, followed by the lines. An array
/// whose next key is taken keeps its elements, because php ignores the failed insertion.
fn eval_collect_lines(
    existing: Option<RuntimeCellHandle>,
    output: &[u8],
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let mut collected = match existing {
        Some(array) => values.copy_array_value(array)?,
        None => values.array_new(eval_output_lines(output).count())?,
    };
    for line in eval_output_lines(output) {
        let Some(index) = values.array_next_index(collected)? else {
            break;
        };
        let key = values.int(index)?;
        let line = values.string_bytes_value(line)?;
        collected = values.array_set(collected, key, line)?;
        values.release(key)?;
        values.release(line)?;
    }
    Ok(collected)
}

/// Distinguishes a command that ran from one that could not be started.
pub(in crate::interpreter) enum EvalShellOutcome {
    /// The command ran. These are the stdout bytes that could be read, which may legitimately be
    /// none, and its exit status as php reports it.
    Ran(Vec<u8>, i64),
    /// The process could not be created, so the command never ran at all.
    SpawnFailed(std::io::Error),
}

/// Reads a command argument, refusing an embedded NUL byte and an empty command like php.
pub(super) fn eval_shell_command_bytes(
    name: &str,
    command: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Vec<u8>, EvalStatus> {
    let spec = eval_declared_builtin_spec(name).ok_or(EvalStatus::UnsupportedConstruct)?;
    eval_refuse_path_nul(spec, &[command], context, values)?;
    let command = values.string_bytes(command)?;
    if command.is_empty() {
        let message = format!("{name}(): Argument #1 ($command) must not be empty");
        return eval_throw_builtin_value_error(&message, context, values);
    }
    Ok(command)
}

/// Reads a started command's output and waits for it. Like php, a read error ends the output and
/// keeps what was read, and a wait that fails is the status -1.
fn eval_collect_command(
    mut stdout: impl Read,
    wait: impl FnOnce() -> std::io::Result<ExitStatus>,
) -> (Vec<u8>, i64) {
    let mut output = Vec::new();
    let _ = stdout.read_to_end(&mut output);
    drop(stdout);
    (output, wait().map_or(EVAL_COMMAND_NO_STATUS, eval_command_status))
}

/// Returns the status php reports: the exit code, or the raw wait status of a killed command.
fn eval_command_status(status: ExitStatus) -> i64 {
    i64::from(status.code().unwrap_or_else(|| status.into_raw()))
}

/// Maximum spawn attempts for one command. Bounded so a genuinely exhausted process table
/// still terminates instead of spinning.
const EVAL_SHELL_SPAWN_ATTEMPTS: u32 = 5;

/// Spawns the shell with captured output and collects it once, outside the retry boundary.
pub(super) fn eval_shell_command_output(command: &[u8]) -> EvalShellOutcome {
    eval_shell_run_with(
        || {
            let _signals = elephc_process_context::SpawnPermit::new();
            Command::new("/bin/sh")
                .arg("-c")
                .arg(OsStr::from_bytes(command))
                .stdin(Stdio::inherit())
                .stdout(Stdio::piped())
                .stderr(Stdio::inherit())
                .spawn()
        },
        |mut child| {
            let stdout = child.stdout.take().expect("the command's stdout is a pipe");
            eval_collect_command(stdout, || child.wait())
        },
        std::thread::sleep,
    )
}

/// Retries only transient spawn errors, with injectable operations for deterministic tests.
fn eval_shell_run_with<Child>(
    mut spawn: impl FnMut() -> std::io::Result<Child>,
    collect: impl FnOnce(Child) -> (Vec<u8>, i64),
    mut sleep: impl FnMut(Duration),
) -> EvalShellOutcome {
    let mut backoff = Duration::from_millis(1);
    for attempt in 1..=EVAL_SHELL_SPAWN_ATTEMPTS {
        match spawn() {
            Ok(child) => {
                let (output, status) = collect(child);
                return EvalShellOutcome::Ran(output, status);
            }
            Err(error) => {
                if attempt == EVAL_SHELL_SPAWN_ATTEMPTS || !eval_shell_spawn_is_transient(&error) {
                    return EvalShellOutcome::SpawnFailed(error);
                }
                sleep(backoff);
                backoff *= 2;
            }
        }
    }
    EvalShellOutcome::SpawnFailed(std::io::Error::from(ErrorKind::WouldBlock))
}

/// Recognizes temporary process or memory exhaustion without retrying persistent errors.
fn eval_shell_spawn_is_transient(error: &std::io::Error) -> bool {
    matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::OutOfMemory)
        || matches!(error.raw_os_error(), Some(libc::EAGAIN) | Some(libc::ENOMEM))
}

/// Echoes captured process output through the eval runtime value hooks.
fn eval_echo_process_output(
    output: &[u8],
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    if output.is_empty() {
        return Ok(());
    }
    let output = values.string_bytes_value(output)?;
    let printed = values.echo(output);
    values.release(output)?;
    printed
}

#[cfg(test)]
mod tests {
    use super::{
        eval_collect_command, eval_shell_run_with, eval_shell_spawn_is_transient, EvalShellOutcome,
    };
    use std::io::{Error, ErrorKind};
    use std::os::unix::process::ExitStatusExt;
    use std::time::Duration;

    /// A shell launched from evaluated PHP receives the original callback signal mask.
    #[test]
    fn deferred_web_callbacks_spawn_terminable_eval_shells() {
        let _callback = elephc_process_context::Deferral::new();
        let outcome = super::eval_shell_command_output(b"kill -TERM $$; printf survived");
        match outcome {
            EvalShellOutcome::Ran(output, status) => {
                assert!(output.is_empty(), "child survived SIGTERM");
                assert_eq!(status, i64::from(libc::SIGTERM));
            }
            _ => panic!("eval shell failed to launch"),
        }
    }

    /// Retries failed spawns with bounded backoff and collects a successful child exactly once.
    #[test]
    fn transient_spawns_retry_before_collecting_output() {
        let mut attempts = 0;
        let mut collected = 0;
        let mut delays = Vec::new();
        let outcome = eval_shell_run_with(
            || {
                attempts += 1;
                match attempts {
                    1 => Err(Error::from_raw_os_error(libc::EAGAIN)),
                    2 => Err(Error::from_raw_os_error(libc::ENOMEM)),
                    _ => Ok(42),
                }
            },
            |child| {
                assert_eq!(child, 42);
                collected += 1;
                (b"once".to_vec(), 3)
            },
            |delay| delays.push(delay),
        );
        assert!(matches!(outcome, EvalShellOutcome::Ran(bytes, 3) if bytes == b"once"));
        assert_eq!((attempts, collected), (3, 1));
        assert_eq!(delays, [Duration::from_millis(1), Duration::from_millis(2)]);
    }

    /// Exhausted and permanent spawn failures preserve errno without collecting a child.
    #[test]
    fn failed_spawns_keep_the_original_error_and_retry_bound() {
        for (errno, expected_attempts) in [(libc::EAGAIN, 5), (libc::EACCES, 1)] {
            let mut attempts = 0;
            let mut delays = Vec::new();
            let outcome = eval_shell_run_with(
                || {
                    attempts += 1;
                    Err::<(), _>(Error::from_raw_os_error(errno))
                },
                |_| panic!("a failed spawn has no child to collect"),
                |delay| delays.push(delay),
            );
            assert!(matches!(outcome, EvalShellOutcome::SpawnFailed(error)
                if error.raw_os_error() == Some(errno)));
            assert_eq!(attempts, expected_attempts);
            assert_eq!(delays.len(), expected_attempts - 1);
            assert!(delays.iter().sum::<Duration>() <= Duration::from_millis(15));
        }
    }

    /// A read error ends the output: the bytes already read and the real status are kept, and a
    /// wait that fails reports php's -1.
    #[test]
    fn a_read_error_keeps_the_output_already_read() {
        /// Yields its bytes once, then fails.
        struct Broken(Option<&'static [u8]>);
        impl std::io::Read for Broken {
            /// Copies the pending bytes, or reports `EIO`.
            fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
                let bytes = self.0.take().ok_or_else(|| Error::from_raw_os_error(libc::EIO))?;
                buffer[..bytes.len()].copy_from_slice(bytes);
                Ok(bytes.len())
            }
        }
        let exited = std::process::ExitStatus::from_raw(7 << 8);
        let collected = eval_collect_command(Broken(Some(b"partial")), || Ok(exited));
        assert_eq!(collected, (b"partial".to_vec(), 7));
        let unwaited = || Err(Error::from_raw_os_error(libc::ECHILD));
        assert_eq!(eval_collect_command(Broken(Some(b"partial")), unwaited), (b"partial".to_vec(), -1));
    }

    /// The two errors a loaded kernel raises when it declines to create a process must be
    /// retryable — this is the classifier that turns a CI flake into a completed command.
    ///
    /// Asserted through BOTH spellings the runner accepts, because the mapping from `errno`
    /// to `ErrorKind` is a std detail that has moved between Rust releases and the
    /// `curl-feature-contract` job compiles with whatever `stable` is on the day it runs.
    #[test]
    fn transient_spawn_errors_are_retryable_through_both_spellings() {
        for raw in [libc::EAGAIN, libc::ENOMEM] {
            assert!(
                eval_shell_spawn_is_transient(&Error::from_raw_os_error(raw)),
                "raw os error {raw} must be retryable"
            );
        }
        for kind in [ErrorKind::WouldBlock, ErrorKind::OutOfMemory] {
            assert!(
                eval_shell_spawn_is_transient(&Error::new(kind, "synthetic")),
                "{kind:?} must be retryable"
            );
        }
    }

    /// NEGATIVE CONTROL: a standing condition must NOT be retried. Retrying `ENOENT` for a
    /// missing `/bin/sh` would turn every such call into five sleeps and the same answer.
    #[test]
    fn standing_spawn_errors_are_not_retryable() {
        for raw in [libc::ENOENT, libc::EACCES, libc::E2BIG] {
            assert!(
                !eval_shell_spawn_is_transient(&Error::from_raw_os_error(raw)),
                "raw os error {raw} must not be retryable"
            );
        }
        assert!(!eval_shell_spawn_is_transient(&Error::new(
            ErrorKind::PermissionDenied,
            "synthetic"
        )));
    }
}

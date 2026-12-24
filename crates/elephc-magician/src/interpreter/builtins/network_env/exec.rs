//! Purpose:
//! Eval registry entry and implementation for `exec` plus shared shell runner helpers.
//!
//! Called from:
//! - `crate::interpreter::builtins::network_env` direct and by-value dispatch.
//! - `crate::interpreter::expressions::eval_call()` for the by-reference outputs of
//!   `exec`, `system` and `passthru`.
//!
//! Key details:
//! - `shell_exec`, `system`, and `passthru` call the runner owned by this file.
//! - Spawn failures and output failures remain distinct from successful empty output.
//! - Only a failed spawn may be retried; a child that started is never executed again.
//! - `exec` returns the last output line and appends every line to `$output`; `system`
//!   echoes the output and returns the last line; `passthru` echoes it and returns null.
//!   All three set `$result_code` to the exit status and throw `ValueError` for an empty
//!   command, like php-src's `php_exec_ex()`.

use std::io::ErrorKind;
use std::process::{Command, Stdio};
use std::time::Duration;

use super::*;

eval_builtin! {
    contract: "exec",
    area: NetworkEnv,
    direct: none,
    values: NetworkEnv,
}

/// Evaluates already materialized `exec()` command arguments.
pub(in crate::interpreter) fn eval_exec_result(
    command: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_process_command_result("exec", command, values)
}

/// Evaluates `exec()`, `system()` or `passthru()` over full eval call metadata, writing
/// `$output` (exec only) and `$result_code` back to the caller's variables.
pub(in crate::interpreter) fn eval_builtin_process_call(
    name: &str,
    args: &[EvalCallArg],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let names: &[&str] = if name == "exec" {
        &["command", "output", "result_code"]
    } else {
        &["command", "result_code"]
    };
    with_eval_call_arguments(args, context, scope, values, |evaluated_args, context, _, values| {
        let (bound, _) = bind_evaluated_ref_builtin_args(names, &evaluated_args, false)?;
        let command = required_evaluated_ref_arg(&bound, 0)?.value;
        let output = if name == "exec" { optional_evaluated_ref_arg(&bound, 1) } else { None };
        let code = optional_evaluated_ref_arg(&bound, names.len() - 1);
        let command = eval_shell_command_string(command, values)?;
        if command.is_empty() {
            return eval_throw_builtin_value_error(
                &format!("{name}(): Argument #1 ($command) must not be empty"),
                context,
                values,
            );
        }
        let outcome = eval_shell_command_output(&command);
        let status = match &outcome {
            EvalShellOutcome::Ran(_, status) => Some(*status),
            _ => None,
        };
        if let (Some(output), EvalShellOutcome::Ran(bytes, _)) = (output, &outcome) {
            let target = output.ref_target.clone().ok_or(EvalStatus::RuntimeFatal)?;
            let array = eval_exec_output_array(output.value, bytes, values)?;
            eval_write_direct_ref_target(
                &target,
                array,
                context,
                values,
                Some(ScopeCellOwnership::Owned),
            )?;
        }
        if let (Some(code), Some(status)) = (code, status) {
            let target = code.ref_target.clone().ok_or(EvalStatus::RuntimeFatal)?;
            let status = values.int(status)?;
            eval_write_direct_ref_target(&target, status, context, values, Some(ScopeCellOwnership::Owned))?;
        }
        eval_process_outcome_result(name, outcome, values)
    })
}

/// Builds the `$output` array: the caller's array (a copy; anything else starts empty)
/// with each trimmed output line appended.
fn eval_exec_output_array(
    existing: RuntimeCellHandle,
    output: &[u8],
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let array = if values.is_array_like(existing)? {
        values.array_clone_shallow(existing)?
    } else {
        values.array_new(0)?
    };
    for line in eval_process_lines(output) {
        let index = match values.array_next_index(array)? {
            Some(index) => index,
            None => values.array_len(array)? as i64,
        };
        let key = values.int(index)?;
        let value = values.string_bytes_value(eval_process_trim(line))?;
        values.array_set(array, key, value)?;
        values.release(key)?;
        values.release(value)?;
    }
    Ok(array)
}

/// Splits captured output into php lines: each ends at `\n`, and a final fragment without
/// one counts when non-empty.
fn eval_process_lines(output: &[u8]) -> Vec<&[u8]> {
    let mut lines: Vec<&[u8]> = output.split(|byte| *byte == b'\n').collect();
    if lines.last().is_some_and(|last| last.is_empty()) {
        lines.pop();
    }
    lines
}

/// Removes the trailing `isspace()` bytes php strips from a returned or appended line.
fn eval_process_trim(line: &[u8]) -> &[u8] {
    let mut end = line.len();
    while end > 0 && matches!(line[end - 1], b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c) {
        end -= 1;
    }
    &line[..end]
}

/// Evaluates one eval process-control builtin over a command expression.
pub(in crate::interpreter) fn eval_builtin_process_command(
    name: &str,
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [command] = args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    let command = eval_expr(command, context, scope, values)?;
    eval_process_command_result(name, command, values)
}

/// Evaluates one already materialized process-control command argument.
pub(in crate::interpreter) fn eval_process_command_result(
    name: &str,
    command: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let command = eval_shell_command_string(command, values)?;
    eval_process_outcome_result(name, eval_shell_command_output(&command), values)
}

/// Distinguishes successful output from errors before and after a child starts.
pub(in crate::interpreter) enum EvalShellOutcome {
    /// The command ran. These are its stdout bytes, which may legitimately be empty, and
    /// its exit status.
    Ran(Vec<u8>, i64),
    /// The process could not be created, so the command never ran at all.
    SpawnFailed(std::io::Error),
    /// The process started, but its output or exit status could not be collected.
    OutputFailed(std::io::Error),
}

/// Maps shell output to the builtin result, preserving operating-system errors in warnings.
pub(in crate::interpreter) fn eval_process_outcome_result(
    name: &str,
    outcome: EvalShellOutcome,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if !matches!(name, "exec" | "shell_exec" | "system" | "passthru") {
        return Err(EvalStatus::UnsupportedConstruct);
    }
    let output = match outcome {
        EvalShellOutcome::Ran(output, _) => output,
        EvalShellOutcome::SpawnFailed(error) => {
            values.warning(&format!("{name}(): Unable to start process: {error}"))?;
            return values.bool_value(false);
        }
        EvalShellOutcome::OutputFailed(error) => {
            values.warning(&format!("{name}(): Unable to collect process output: {error}"))?;
            return values.bool_value(false);
        }
    };
    let last = || {
        eval_process_lines(&output)
            .last()
            .map_or(&[][..], |line| eval_process_trim(line))
            .to_vec()
    };
    match name {
        "shell_exec" => values.string_bytes_value(&output),
        "exec" => values.string_bytes_value(&last()),
        "system" => {
            eval_echo_process_output(&output, values)?;
            values.string_bytes_value(&last())
        }
        "passthru" => {
            eval_echo_process_output(&output, values)?;
            values.null()
        }
        // Unreachable: the name was validated above. Kept rather than `unreachable!()` so a
        // future name added to one list and not the other cannot panic through eval.
        _ => Err(EvalStatus::UnsupportedConstruct),
    }
}

/// Converts a PHP command cell into the host shell string accepted by `Command`.
fn eval_shell_command_string(
    command: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<String, EvalStatus> {
    let command = values.string_bytes(command)?;
    Ok(String::from_utf8_lossy(&command).into_owned())
}

/// Maximum spawn attempts for one command. Bounded so a genuinely exhausted process table
/// still terminates instead of spinning.
const EVAL_SHELL_SPAWN_ATTEMPTS: u32 = 5;

/// Spawns the shell with captured output and collects it once, outside the retry boundary.
fn eval_shell_command_output(command: &str) -> EvalShellOutcome {
    eval_shell_run_with(
        || {
            let _signals = elephc_process_context::SpawnPermit::new();
            Command::new("/bin/sh")
                .arg("-c")
                .arg(command)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
        },
        |child| child.wait_with_output().map(|output| (output.stdout, output.status.code().map_or(-1, i64::from))),
        std::thread::sleep,
    )
}

/// Retries only transient spawn errors, with injectable operations for deterministic tests.
fn eval_shell_run_with<Child>(
    mut spawn: impl FnMut() -> std::io::Result<Child>,
    collect: impl FnOnce(Child) -> std::io::Result<(Vec<u8>, i64)>,
    mut sleep: impl FnMut(Duration),
) -> EvalShellOutcome {
    let mut backoff = Duration::from_millis(1);
    for attempt in 1..=EVAL_SHELL_SPAWN_ATTEMPTS {
        match spawn() {
            Ok(child) => {
                return match collect(child) {
                    Ok(output) => EvalShellOutcome::Ran(output.0, output.1),
                    Err(error) => EvalShellOutcome::OutputFailed(error),
                };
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
    values.echo(output)
}

#[cfg(test)]
mod tests {
    use super::{eval_shell_run_with, eval_shell_spawn_is_transient, EvalShellOutcome};
    use std::io::{Error, ErrorKind};
    use std::time::Duration;

    /// A shell launched from evaluated PHP receives the original callback signal mask.
    #[test]
    fn deferred_web_callbacks_spawn_terminable_eval_shells() {
        let _callback = elephc_process_context::Deferral::new();
        let outcome = super::eval_shell_command_output("kill -TERM $$; printf survived");
        match outcome {
            EvalShellOutcome::Ran(output, _) => assert!(output.is_empty(), "child survived SIGTERM"),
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
                Ok((b"once".to_vec(), 0))
            },
            |delay| delays.push(delay),
        );
        assert!(matches!(outcome, EvalShellOutcome::Ran(bytes, 0) if bytes == b"once"));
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

    /// A transient-looking output error must never start a second child or sleep.
    #[test]
    fn collecting_output_cannot_reexecute_a_started_command() {
        for errno in [libc::EAGAIN, libc::ENOMEM, libc::ECHILD] {
            let mut attempts = 0;
            let outcome = eval_shell_run_with(
                || {
                    attempts += 1;
                    Ok(())
                },
                |_| Err(Error::from_raw_os_error(errno)),
                |_| panic!("output errors must not enter the spawn backoff"),
            );
            assert!(matches!(outcome, EvalShellOutcome::OutputFailed(error)
                if error.raw_os_error() == Some(errno)));
            assert_eq!(attempts, 1);
        }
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

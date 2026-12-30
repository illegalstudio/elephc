//! Purpose:
//! Renders typed link plans into deterministic macOS and Linux tool invocations.
//! Executes prepared assembler/linker commands without owning dependency discovery.
//!
//! Called from:
//! - `crate::linker` after bridge resolution and optional archive deduplication.
//!
//! Key details:
//! - Rendering is pure and unit-testable; SDK and Homebrew probes are injected as data.
//! - Whole-archive flags are scoped to exactly one archive and item order is preserved.

use elephc_core::platform::TargetToolchain;
use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::process::Command;

use elephc_core::platform::{AppleVariant, Platform, Target};
use elephc_core::emit::Emit;
use crate::link_plan::{LinkItem, LinkOrigin, LinkPlan, LinuxLinkMode};

/// ELF hardening options applied to every Linux output, in driver (`-Wl,`) form
/// so they reach `ld` verbatim for both the GCC and Clang drivers.
///
/// - `noexecstack`: elephc assembles its objects with `as`, which never emits a
///   `.note.GNU-stack` section, so GNU ld infers an **executable** stack
///   (`PT_GNU_STACK` `RWE`) and warns that the inference is deprecated. Nothing
///   elephc produces needs it: there is no JIT, and fiber stacks are `mmap`ed
///   `PROT_READ|PROT_WRITE` with a `PROT_NONE` guard page
///   (`codegen_support::runtime::fibers::alloc`).
/// - `relro` + `now`: resolve relocations eagerly and remap the relocated head
///   of the data segment read-only. This also covers the `-static-pie` output
///   that default-PIE drivers already produce from `-static`, where the RELRO
///   segment holds the self-relocated GOT.
///
/// None of the three can fail a link: `ld` accepts all of them for static,
/// dynamic, and `-shared` outputs, and silently ignores the ones that do not
/// apply to a given output kind.
pub const LINUX_HARDENING_FLAGS: [&str; 3] = ["-Wl,-z,noexecstack", "-Wl,-z,relro", "-Wl,-z,now"];

/// Paths for the final output and its two required input objects.
pub struct LinkPaths<'a> {
    /// Final executable or shared-library path.
    pub bin: &'a Path,
    /// Generated user-code object path.
    pub object: &'a Path,
    /// Cached runtime object path.
    pub runtime: &'a Path,
}

/// macOS SDK values resolved before pure command rendering begins.
pub struct MacSdk<'a> {
    /// Absolute SDK root passed through `-syslibroot`.
    pub path: &'a str,
    /// Minimum and SDK version passed through `-platform_version`.
    pub version: &'a str,
}

/// A fully rendered tool program and argument vector.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedCommand {
    pub program: OsString,
    args: Vec<OsString>,
}

impl RenderedCommand {
    /// Converts this inert representation into a process command.
    fn into_command(self) -> Command {
        let mut command = Command::new(self.program);
        command.args(self.args);
        command
    }

    /// Replaces the program with a resolved absolute path to the same tool, keeping every argument.
    pub fn use_program(&mut self, program: impl Into<OsString>) {
        self.program = program.into();
    }

    /// Returns a copy with the value after `-syslibroot` and after `-o` replaced.
    pub fn with_syslibroot_and_output(&self, root: &OsStr, output: &Path) -> RenderedCommand {
        let mut copy = self.clone();
        for index in 0..copy.args.len().saturating_sub(1) {
            if copy.args[index] == "-syslibroot" {
                copy.args[index + 1] = root.to_owned();
            } else if copy.args[index] == "-o" {
                copy.args[index + 1] = output.as_os_str().to_owned();
            }
        }
        copy
    }

    /// Returns arguments as lossy strings for focused renderer tests.
    pub fn arguments_lossy(&self) -> Vec<String> {
        self.args
            .iter()
            .map(|argument| argument.to_string_lossy().into_owned())
            .collect()
    }
}

/// Renders one target linker command from typed inputs without spawning a process.
pub fn render_link_command(
    target: Target,
    emit: Emit,
    paths: LinkPaths<'_>,
    plan: &LinkPlan,
    needs_libdl: bool,
    mac_sdk: Option<MacSdk<'_>>,
    homebrew_paths: &[&str],
) -> RenderedCommand {
    match target.platform {
        Platform::MacOS => render_macos_command(
            target,
            emit,
            paths,
            plan,
            mac_sdk.expect("macOS link rendering requires an SDK"),
            homebrew_paths,
        ),
        Platform::Linux => render_linux_command(target, emit, paths, plan, needs_libdl),
        Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
    }
}

/// Executes a rendered linker command, returning the failure diagnostic instead of exiting.
pub fn execute_link_command(rendered: RenderedCommand) -> Result<(), String> {
    let mut command = rendered.into_command();
    run_tool("Linker", &mut command)
}

/// Executes a macOS link, through the flat libSystem stub where it applies (see
/// `libsystem_stub`), and returns the failure diagnostic like [`execute_link_command`].
///
/// A failed stub link is retried against the real SDK, whose output is what gets reported.
pub fn execute_macos_link(
    rendered: RenderedCommand,
    sdk_path: &str,
    sdk_version: &str,
    eligible: bool,
    bin: &Path,
) -> Result<(), String> {
    let run = |root: &OsStr, out: &Path| {
        rendered.with_syslibroot_and_output(root, out).into_command().output()
    };
    let output = super::libsystem_stub::link_with_stub(
        super::libsystem_stub::StubMode::from_env(),
        eligible,
        sdk_path,
        sdk_version,
        bin,
        &run,
    )
    .map_err(|message| format!("Failed to run Linker: {message}"))?;
    finish_captured_tool("Linker", output.status, &output.stdout, &output.stderr)
}

/// Reports the output a finished tool left in `stdout` and `stderr` as [`run_tool`] does: on
/// the terminal's stderr from the command line, or kept while the library API collects output
/// (appended to the failure message, or a warning line when the tool succeeded).
fn finish_captured_tool(
    name: &str,
    status: std::process::ExitStatus,
    stdout: &[u8],
    stderr: &[u8],
) -> Result<(), String> {
    let failure = || format!("{name} failed with exit code {status}");
    if !elephc_core::errors::sink::is_collecting() {
        let mut sink = std::io::stderr();
        let _ = std::io::Write::write_all(&mut sink, stdout);
        let _ = std::io::Write::write_all(&mut sink, stderr);
        return if status.success() { Ok(()) } else { Err(failure()) };
    }
    let mut text = String::from_utf8_lossy(stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(stderr));
    let tool_output = text.trim_end();
    if status.success() {
        if !tool_output.is_empty() {
            elephc_core::errors::sink::emit_line(
                elephc_core::errors::sink::LineSeverity::Warning,
                tool_output.to_string(),
            );
        }
        Ok(())
    } else {
        Err(with_tool_output(failure(), tool_output))
    }
}

/// Executes a prepared external tool and returns a concise failure diagnostic.
///
/// Tool output is captured and forwarded to stderr: stdout belongs to the compiled program
/// (especially under `elephc run`), so a driver or linker note must never be written there.
/// While the library API collects output, the tool's text is kept instead: appended to the
/// failure message, or reported as a warning line when the tool succeeded.
pub fn run_tool(name: &str, command: &mut Command) -> Result<(), String> {
    let collecting = elephc_core::errors::sink::is_collecting();
    let mut captured = Vec::new();
    let status = if collecting {
        execute_tool(command, &mut captured)
    } else {
        execute_tool(command, &mut std::io::stderr())
    };
    let tool_output = String::from_utf8_lossy(&captured).trim_end().to_string();
    match status {
        Ok(status) if status.success() => {
            if !tool_output.is_empty() {
                elephc_core::errors::sink::emit_line(elephc_core::errors::sink::LineSeverity::Warning, tool_output);
            }
            Ok(())
        }
        Ok(status) => Err(with_tool_output(
            format!("{name} failed with exit code {status}"),
            &tool_output,
        )),
        Err(error) => Err(format!("Failed to run {name}: {error}")),
    }
}

/// Appends a tool's captured output to its failure message, when there is any.
fn with_tool_output(message: String, tool_output: &str) -> String {
    if tool_output.is_empty() {
        message
    } else {
        format!("{tool_output}\n{message}")
    }
}

/// Runs `command` and returns its exit status, with its output captured into the returned
/// text while the library API collects output, or inherited by the terminal otherwise.
pub fn status_capturing_when_collecting(
    command: &mut Command,
) -> std::io::Result<(std::process::ExitStatus, String)> {
    if elephc_core::errors::sink::is_collecting() {
        let output = command.output()?;
        let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
        text.push_str(&String::from_utf8_lossy(&output.stderr));
        Ok((output.status, text.trim_end().to_string()))
    } else {
        Ok((command.status()?, String::new()))
    }
}

/// Runs one tool, copying its stdout and stderr into `sink` in that order.
pub fn execute_tool(
    command: &mut Command,
    sink: &mut dyn std::io::Write,
) -> std::io::Result<std::process::ExitStatus> {
    let output = command.output()?;
    // The tool's status is authoritative: a closed sink (EPIPE on stderr, for example)
    // must not turn a successful assemble/link into a reported execution failure.
    let _ = sink.write_all(&output.stdout);
    let _ = sink.write_all(&output.stderr);
    Ok(output.status)
}

/// Returns the minimum-OS version recorded in `-platform_version`.
///
/// macOS keeps its long-standing behaviour of reporting the SDK version as the
/// deployment floor, so existing binaries are unaffected. iOS cannot: its SDK
/// versions run far ahead of any sensible floor, and recording one would refuse
/// to load on every device below it. `13.0` is the oldest release the arm64-only
/// backend can target anyway.
fn apple_min_os_version<'a>(target: Target, sdk_version: &'a str) -> &'a str {
    match target.apple_variant {
        AppleVariant::MacOS => sdk_version,
        AppleVariant::IOS | AppleVariant::IOSSimulator => {
            elephc_core::platform::APPLE_IOS_MIN_OS
        }
    }
}

/// Renders the existing direct-`ld` macOS command shape from a typed plan.
fn render_macos_command(
    target: Target,
    emit: Emit,
    paths: LinkPaths<'_>,
    plan: &LinkPlan,
    sdk: MacSdk<'_>,
    homebrew_paths: &[&str],
) -> RenderedCommand {
    let mut args = vec![OsString::from("-arch"), OsString::from(target.darwin_arch_name())];
    match emit {
        Emit::Executable => {
            args.extend([OsString::from("-e"), OsString::from("_main")]);
            args.push(OsString::from("-dead_strip"));
        }
        Emit::Phpext => unreachable!("PHP extensions use their host SDK linker"),
        Emit::Staticlib => unreachable!("a static library is archived with ar, never linked"),
        Emit::Cdylib => {
            let install_name = paths
                .bin
                .file_name()
                .and_then(|name| name.to_str())
                .map(|name| format!("@rpath/{name}"))
                .unwrap_or_else(|| "@rpath/libelephc_module.dylib".to_string());
            args.extend([
                OsString::from("-dylib"),
                OsString::from("-install_name"),
                OsString::from(install_name),
                // Collectable for the same reason as the Linux shared library: every symbol
                // outside the export allowlist is `.private_extern`, so it is no longer an export
                // and no longer a root. Mach-O needed the marking more than ELF did — there every
                // `.globl` is an export by definition, so an unmarked dylib has no dead code at
                // all from the linker's point of view.
                OsString::from("-dead_strip"),
            ]);
        }
    }
    args.extend([
        OsString::from("-o"),
        paths.bin.as_os_str().to_owned(),
        paths.object.as_os_str().to_owned(),
        paths.runtime.as_os_str().to_owned(),
        OsString::from("-syslibroot"),
        OsString::from(sdk.path),
        OsString::from("-platform_version"),
        OsString::from(target.apple_platform_name()),
        OsString::from(apple_min_os_version(target, sdk.version)),
        OsString::from(sdk.version),
    ]);

    append_search_paths(&mut args, plan);
    if plan.needs_default_macos_library_paths() {
        for path in homebrew_paths {
            args.push(OsString::from(format!("-L{path}")));
        }
    }
    append_link_inputs(&mut args, plan, Platform::MacOS);
    // Keep native dependencies before the platform runtime in the final link order.
    args.push(OsString::from("-lSystem"));
    append_frameworks(&mut args, plan);

    RenderedCommand {
        program: OsString::from("ld"),
        args,
    }
}

/// Renders a Linux GCC-driver link command and honors the plan's static preference.
fn render_linux_command(
    target: Target,
    emit: Emit,
    paths: LinkPaths<'_>,
    plan: &LinkPlan,
    needs_libdl: bool,
) -> RenderedCommand {
    let mut args = Vec::new();
    match emit {
        Emit::Executable => args.push(OsString::from("-Wl,--gc-sections")),
        Emit::Phpext => unreachable!("PHP extensions use their host SDK linker"),
        Emit::Staticlib => unreachable!("a static library is archived with ar, never linked"),
        Emit::Cdylib => {
            args.push(OsString::from("-shared"));
            // A shared library collects the same unreachable helpers an executable does. The
            // prerequisite is already in place and was the reason this was withheld: every symbol
            // outside the export allowlist is marked `.hidden`, so it is not a dynsym root and is
            // collectable. Without that marking `--gc-sections` would be inert here, since every
            // `.globl __rt_*` would be an export and therefore a root.
            //
            // A helper reached only through a data pointer — the runtime `.data` holds vtables of
            // `.quad __rt_*` — stays alive: that is a relocation from a retained section, which
            // the collector follows like any other reference.
            args.push(OsString::from("-Wl,--gc-sections"));
        }
    }
    args.extend(LINUX_HARDENING_FLAGS.iter().copied().map(OsString::from));
    args.extend([
        OsString::from("-o"),
        paths.bin.as_os_str().to_owned(),
        paths.object.as_os_str().to_owned(),
        paths.runtime.as_os_str().to_owned(),
    ]);
    if matches!(emit, Emit::Executable) && matches!(plan.linux_mode(), LinuxLinkMode::Static) {
        args.push(OsString::from("-static"));
    }
    let has_link_inputs = has_link_inputs(plan);
    if has_link_inputs {
        args.push(OsString::from("-Wl,--no-as-needed"));
    }
    args.extend([OsString::from("-lm"), OsString::from("-lpthread")]);
    if needs_libdl {
        args.push(OsString::from("-ldl"));
    }
    append_search_paths(&mut args, plan);
    if bridge_archive_count(plan) >= 2 {
        args.push(OsString::from("-Wl,--allow-multiple-definition"));
    }
    append_link_inputs(&mut args, plan, Platform::Linux);
    if has_link_inputs {
        args.push(OsString::from("-Wl,--as-needed"));
    }

    RenderedCommand {
        program: OsString::from(target.linker_cmd()),
        args,
    }
}

/// Appends every typed search path before archive and named-library inputs.
fn append_search_paths(args: &mut Vec<OsString>, plan: &LinkPlan) {
    for item in plan.items() {
        if let LinkItem::SearchPath(path) = item {
            let mut argument = OsString::from("-L");
            argument.push(path);
            args.push(argument);
        }
    }
}

/// Appends ordered archives and named libraries using target whole-archive syntax.
fn append_link_inputs(args: &mut Vec<OsString>, plan: &LinkPlan, platform: Platform) {
    for item in plan.items() {
        match item {
            LinkItem::StaticArchive {
                path,
                whole_archive,
                ..
            } => match (platform, whole_archive) {
                (Platform::MacOS, true) => {
                    args.push(OsString::from("-force_load"));
                    args.push(path.as_os_str().to_owned());
                }
                (Platform::Linux, true) => {
                    args.push(OsString::from("-Wl,--whole-archive"));
                    args.push(path.as_os_str().to_owned());
                    args.push(OsString::from("-Wl,--no-whole-archive"));
                }
                (Platform::MacOS | Platform::Linux, false) => {
                    args.push(path.as_os_str().to_owned());
                }
                (Platform::Windows, _) => {
                    panic!("Windows target is not yet supported (see issue #379)")
                }
            },
            LinkItem::NamedLibrary { name, .. } if name != "System" => {
                args.push(OsString::from(format!("-l{name}")));
            }
            LinkItem::UndefinedSymbol { name, .. } => {
                args.push(OsString::from("-u"));
                args.push(OsString::from(if platform == Platform::MacOS {
                    format!("_{name}")
                } else {
                    name.clone()
                }));
            }
            LinkItem::NamedLibrary { .. }
            | LinkItem::SearchPath(_)
            | LinkItem::Framework(_) => {}
        }
    }
}

/// Appends Apple framework pairs in their typed plan order.
fn append_frameworks(args: &mut Vec<OsString>, plan: &LinkPlan) {
    for item in plan.items() {
        if let LinkItem::Framework(framework) = item {
            args.extend([OsString::from("-framework"), OsString::from(framework)]);
        }
    }
}

/// Returns whether a plan contains an archive or non-System named library.
fn has_link_inputs(plan: &LinkPlan) -> bool {
    plan.items().iter().any(|item| match item {
        LinkItem::StaticArchive { .. } => true,
        LinkItem::NamedLibrary { name, .. } => name != "System",
        LinkItem::UndefinedSymbol { .. } => true,
        LinkItem::SearchPath(_) | LinkItem::Framework(_) => false,
    })
}

/// Counts bridge staticlib archives that can duplicate Rust runtime members.
///
/// Every Rust `staticlib` bundles the allocator shims, std rcgu objects, and any
/// shared dependency (e.g. rustls in both `elephc_pdo` and `elephc_tls`), so as
/// soon as TWO bridge archives each contribute at least one member, GNU ld sees
/// multiple definitions — with or without `--whole-archive`. A program that
/// auto-detects several bridges (PDO's prelude alone plans pdo+tls+phar+crypto)
/// therefore needs `--allow-multiple-definition` exactly like a forced
/// whole-archive pair; the duplicates are identical objects from one workspace
/// build, so first-definition-wins is sound.
fn bridge_archive_count(plan: &LinkPlan) -> usize {
    plan.items()
        .iter()
        .filter(|item| {
            matches!(
                item,
                LinkItem::StaticArchive {
                    origin: LinkOrigin::Bridge { .. },
                    ..
                }
            )
        })
        .count()
}



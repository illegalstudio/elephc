# PHP readline

- [x] Add the `elephc-readline` bridge crate: a pure-Rust GNU Readline 8.3 compatible line editor (emacs key bindings, history navigation and incremental search, kill ring, undo, completion with GNU's matching, insertion and listing rules, filename completion fallback), the history list and its file format, the `readline_info()` variables, the callback interface, terminal and signal handling, with crate tests driving the editor through a fake terminal.
- [x] Catalogue the 13 functions and `READLINE_LIB` in the shared builtin contract, and retire the compiler-resident `readline()` builtin (`RuntimeFnId::Readline`).
- [x] Declare the PHP surface in an injected prelude over `extern "elephc_readline"` and wire detection, the pipeline, `--with-readline`, the autoload probe, strict PHP and the linker bridge table.
- [x] Restore the terminal on every process exit path while the callback interface keeps it in raw mode.
- [x] Forward the functions from `eval()` through Magician; keep Magician's plain `readline()` when the host has no bridge.
- [x] Port php-src's `ext/readline/tests`, and add codegen, pseudo-terminal, error and eval tests.
- [x] Add the example and the handwritten and generated documentation.
- [x] Add the bridge to every CI build, archive, release and iOS list, with an iOS compile-and-link job.

## Decisions

- **GNU flavour.** `READLINE_LIB` is `"readline"` and `readline_info()` exposes GNU's
  14 variables, because the reference PHP (8.5.10, the vendored baseline) is built
  against GNU Readline 8.3. `library_version` answers `"8.3"`, the behaviour level the
  bridge emulates.
- **Piped input keeps today's behaviour** (user decision, 2026-12-05). When stdin is not a
  terminal, `readline()` prints the prompt and returns the raw line without echo or
  editing, as libedit builds of PHP and the previous elephc builtin do. GNU builds of
  PHP run the editor on piped input (echo, control keys, `\r` as accept-line); that
  difference is documented. The same holds for the callback interface.
- **`TERM=dumb`** reads the line in canonical mode (the terminal driver edits), so
  Emacs shell buffers and similar hosts keep working.
- **No inputrc, no vi mode.** Key bindings are GNU's emacs defaults; `~/.inputrc` is not
  read. Documented as a difference.
- **The prompt bypasses output buffering**, as in PHP: the bridge writes it to fd 1.

## Implementation

`crates/elephc-readline` is a pure-Rust staticlib (`libc` for termios, `ioctl`,
`sigaction`; `unicode-width` for display widths). The editor is a state machine fed
with input bytes; it never calls PHP. Completion is inverted: the editor stops with a
completion request (`text`, `start`, `end`), the prelude calls the PHP callback, hands
the returned strings back, and the editor resumes. The callback interface works the
same way: `readline_callback_read_char()` reads what is available and reports each
finished line (or end of input) to the prelude, which calls the PHP handler.

Matching follows php-src's `_readline_command_generator` (entries converted to string,
prefix comparison of C strings) and GNU's post-processing (sort, duplicate removal,
longest common prefix, the append character only at end of line, the bell for
ambiguous matches, listing on the second Tab, `Display all N possibilities?` from 100
matches, `--More--` paging). An empty array from the callback inserts the append
character, as GNU does; `null` matches fall back to filename completion unless
`attempted_completion_over` is set.

History: `readline_read_history()` skips empty lines, strips `\r\n`, and drops a
final line without a newline; `readline_write_history()` creates the file with mode
0600; a missing filename means `~/.history`. Editing a recalled history line stores
the edit back into the entry when the cursor leaves it, as GNU does.

## Exit paths

The callback interface keeps the terminal in raw mode between calls. The bridge
restores it from its signal handlers, and compiled programs that link the bridge
call `elephc_readline_exit_hook` from the process-exit sequence.
`block_emit` chains it after a hosted extension's hook and before the APM flush, so
every exit hook in a program runs with the exit status.

## php-src cases

`tests/codegen/readline_php_src.rs` carries the GNU-build cases of the PHP-8.5 branch.
Two of them follow fixes that landed after 8.5.10: `pending_input` and
`completion_append_character` keep a non-ASCII first byte unsigned (8.5.10 answers a
signed `pending_input` and crashes on a non-ASCII append character). The libedit,
`php -a` shell and `open_basedir` cases do not apply.

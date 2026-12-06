---
title: "Readline"
description: "PHP's readline extension: interactive line editing with history and completion, the callback interface, readline_info(), history files and the READLINE_LIB constant."
sidebar:
  order: 32
---

Elephc implements PHP's `ext/readline` as a GNU Readline build of PHP exposes it: all
13 `readline*` functions and the `READLINE_LIB` constant. The surface is available on
every supported target, in compiled code and inside `eval()`.

## Setup

There is nothing to install. A program that calls a `readline*` function links the
`elephc_readline` bridge automatically:

```bash
elephc build main.php
```

The bridge is a line editor written in Rust on top of the platform's terminal
interface (termios). It does not link GNU Readline or libedit, so the binary has no
native dependency and no license constraint from them. A program that only reads
`READLINE_LIB` links nothing.

Use `--with-readline` when the only use of the surface is in `eval()` source the
compiler cannot read:

```bash
elephc build main.php --with-readline
```

## Reading lines

```php
<?php
readline_completion_function(function (string $word, int $start, int $end): array {
    return ['help', 'history', 'quit'];
});

while (($line = readline("> ")) !== false) {
    if ($line === "quit") {
        break;
    }
    if ($line !== "") {
        readline_add_history($line);
    }
    echo "you typed: $line\n";
}
```

On a terminal, `readline()` shows the prompt and edits the line with GNU Readline's
default emacs key bindings. It returns the line without its newline, or `false` when
the user presses Ctrl-D on an empty line. Like PHP, it does not add the line to the
history: call `readline_add_history()` for the lines you want to keep.

The prompt is written straight to the terminal, so it is not captured by `ob_start()`,
as in PHP.

### Redirected input

When standard input is not a terminal (a pipe or a file), or when `TERM` is unset,
empty or `dumb`, nothing is edited: `readline()` prints the prompt and reads one line
as is. The line comes back without its `"\n"` (a `"\r"` before it is kept, so
`"abc\r\n"` reads as `"abc\r"`), an unterminated last line comes back whole, and the
end of the input is `false`.

This is the one place where elephc deliberately differs from a GNU build of PHP, which
also echoes each line it reads from a pipe. Scripts that read a pipe line by line get
exactly the input, as they did with elephc's earlier `readline()`.

## Editing keys

| Keys | Action |
| --- | --- |
| Left, Right, Ctrl-B, Ctrl-F | Move one character (ringing at either end of the line, as in GNU) |
| Alt-B, Alt-F, Ctrl-Left, Ctrl-Right | Move one word |
| Home, End, Ctrl-A, Ctrl-E | Move to the start or end of the line |
| Backspace, Ctrl-H | Delete the character before the cursor |
| Delete, Ctrl-D | Delete the character under the cursor (Ctrl-D on an empty line ends the input) |
| Ctrl-K, Ctrl-U, Ctrl-X Backspace | Kill to the end or the start of the line |
| Ctrl-W, Alt-Backspace, Alt-D, Ctrl-Delete | Kill the previous or the next word |
| Ctrl-Y, Alt-Y | Yank the last kill, then rotate through older kills |
| Ctrl-T, Alt-T | Transpose characters or words |
| Alt-U, Alt-L, Alt-C | Upper-case, lower-case or capitalize the next word |
| Alt-\ | Delete the spaces around the cursor |
| Ctrl-] , Alt-Ctrl-] | Jump to the next or previous occurrence of a character |
| Ctrl-_ , Ctrl-X Ctrl-U | Undo (typed characters undo in runs of up to 20 bytes, as in GNU) |
| Alt-R, Alt-Ctrl-R | Revert the line to how it was loaded |
| Up, Down, Ctrl-P, Ctrl-N | Previous or next history entry |
| Alt-<, Alt-> | First history entry, or back to the new line |
| Page Up, Page Down | Previous or next history entry that starts with the text before the cursor (with nothing before the cursor, like Up and Down) |
| Ctrl-R, Ctrl-S | Incremental history search backward or forward, as GNU's: pressed again on an empty search, they reuse the last search string; Ctrl-W and Ctrl-Y add the next word or the rest of the line to it; Escape on its own (after GNU's 0.1 s wait for a following key) and Ctrl-J stop on the match; another control key, a cursor key or an Alt key stops and runs; Ctrl-G cancels. Ctrl-S reaches readline only after `stty -ixon`, as in GNU |
| Alt-. , Alt-_ | Insert the last word of the previous history entry; again, replace it with the last word of the entry before |
| Alt-Ctrl-Y | Insert the first argument (the second word) of the previous history entry |
| Alt-& , Alt-~ | Expand the `~` or `~user` that starts the word at the cursor |
| Tab, Alt-Escape | Complete; a second Tab lists the matches |
| Alt-? , Alt-= , Alt-* | List the matches, or insert all of them |
| Ctrl-Q, Ctrl-V | Insert the next key literally |
| Ctrl-@ , Alt-Space, Ctrl-X Ctrl-X | Set the mark, or swap it with the cursor |
| Alt-# | Comment the line out and accept it |
| Ctrl-L, Alt-Ctrl-L | Clear the screen (Alt-Ctrl-L also clears the scrollback) |
| Insert | Toggle overwrite mode |
| Enter, Ctrl-J, Ctrl-M, Ctrl-O | Accept the line |

Pasted text arrives as one insertion through bracketed paste. Wide characters and
combining marks are measured by their display width, and lines longer than the
terminal wrap. The editor follows terminal resizes and redraws the line after the
program is suspended with Ctrl-Z and resumed. Ctrl-C and the other signals restore
the terminal before the program reacts to them, so an interrupted program never leaves
the terminal in raw mode.

As in GNU Readline, an edited history entry keeps its edit and its undo list when you
move away from it, so Ctrl-_ and Alt-R still work when you come back to it, even on a
later line; Alt-R gives back the original text. Accepting a line edited on a history entry
returns the edited line and gives the entry back its original text. The history position
is shared with the PHP functions, as in GNU: entries a completion callback adds appear
under the line being edited, so the next history command stores the line into the
entry it finds there.

There is no `~/.inputrc`, no vi mode, no numeric arguments and no keyboard macros: the
keys GNU binds to them (Alt-Ctrl-J, Alt-digits, Ctrl-X ( and so on) do nothing. The
commands that read a string in the prompt area are not bound either: Alt-P and Alt-N
(non-incremental history search) and Alt-X (`execute-named-command`, new in GNU Readline
8.3) ring the bell. Other unbound keys ring the bell, as in GNU.

## History

```php
<?php
readline_read_history();              // appends the lines of ~/.history, if it exists
readline_add_history("ls -l");
var_dump(readline_list_history());    // ["ls -l"] plus what the file held
readline_write_history("/tmp/my_history");
readline_clear_history();
```

The history file is one entry per line. Without a file name the functions use
`$HOME/.history`, as GNU Readline does. Reading skips empty lines, drops a `"\r"`
before a newline and ignores an unterminated last line; it appends to the list.
Writing replaces the file, which is created with mode `0600`. Both return `false` when
the file cannot be read or written, and a file name with a NUL byte throws a
`ValueError`.

An entry ends at its first NUL byte, as GNU Readline stores C strings.

## Completion

`readline_completion_function()` registers a callable that receives the word before
the cursor and its start and end byte offsets in the line, and returns the candidates:

```php
<?php
$commands = ['commit', 'checkout', 'cherry-pick', 'clone'];
readline_completion_function(function (string $word) use ($commands): array {
    return $commands;
});
```

As in PHP, the candidates that do not start with the word are discarded, so a callback
may return its whole list. One match is inserted with a space after it
(`completion_append_character`, see below); several matches insert their common
prefix and ring the bell, and a second Tab lists them. A listing of 100 or more matches
asks first, and a long listing pauses at each screen with `--More--`.

An empty array completes nothing. When the callback returns something other than an
array, or no candidate matches, the editor completes file names instead, unless
`readline_info('attempted_completion_over', 1)` was set. A word is delimited by the
characters `` \t\n"\'`@$><=;|&{( `` and a space.

An exception thrown by the callback does not interrupt the line: it is thrown when
`readline()` (or `readline_callback_read_char()`) returns, as in PHP, and the callback
is not called again for that line.

## The callback interface

The callback interface reads the line one character at a time, so a program can wait
on other input in between, for example with `stream_select()`:

```php
<?php
readline_callback_handler_install("> ", function (?string $line): void {
    if ($line === null) {           // Ctrl-D on an empty line
        readline_callback_handler_remove();
        exit;
    }
    readline_add_history($line);
    echo "got: $line\n";
});

while (true) {
    $read = [STDIN];
    $write = $except = null;
    if (stream_select($read, $write, $except, 1) > 0) {
        readline_callback_read_char();
    } else {
        // other work
    }
}
```

`readline_callback_handler_install()` prints the prompt and puts the terminal in
editing mode until `readline_callback_handler_remove()`. Each finished line is passed
to the handler, then the prompt is shown again, unless the handler removed or
reinstalled itself. `readline_redisplay()` redraws the prompt and the line, and
`readline_on_new_line()` tells the editor the cursor is on a fresh line (call it after
printing something of your own, before `readline_redisplay()`).

When the program exits while a handler is installed, the terminal is restored, as
PHP does at shutdown.

A library (`--emit cdylib`, `--emit staticlib` or `--emit phpext`) cannot call the
`readline*` functions from exported code: the library build rejects any foreign call an
export can reach, as it does for `exit()`, because it cannot prove the call never ends
the host process (see [Shared Libraries](../beyond-php/cdylib.md)). A library therefore
never puts the host's terminal in raw mode.

## readline_info()

Without arguments `readline_info()` returns the editor's variables; with a name it
returns one of them, and with a value it sets it and returns the previous value. Names
are case-insensitive and an unknown name returns `null`.

| Name | Type | Settable | Meaning |
| --- | --- | --- | --- |
| `line_buffer` | string | yes | The line being edited (setting it also sets `end` to its length in bytes; reading stops at a NUL byte, as in PHP) |
| `point` | int | no | Cursor offset in bytes |
| `end` | int | no | Length of the line in bytes |
| `mark` | int | no | The mark's offset |
| `done` | int | yes | Non-zero ends the line being read |
| `pending_input` | int | yes | A character to read before the terminal's input (set from a string's first byte) |
| `prompt` | string | no | The current prompt |
| `terminal_name` | string | no | `TERM`, once the editor has started |
| `completion_append_character` | string | yes | Appended after a unique match (`" "`; set from a string's first byte) |
| `completion_suppress_append` | bool | yes | Do not append it, for the current completion |
| `erase_empty_line` | int | yes | Erase the prompt when an empty line is accepted |
| `library_version` | string | no | `"8.3"`, the GNU Readline version whose behaviour the editor follows |
| `readline_name` | string | yes | The application name (`"other"`) |
| `attempted_completion_over` | int | yes | Do not fall back to file name completion, for the current completion |

`completion_append_character`, `completion_suppress_append` and
`attempted_completion_over` are reset by each completion before the callback runs, so
set them from inside the callback, as with GNU Readline.

## Inside eval()

`eval()` code calls the same compiled functions, so it shares the program's history,
completion function and handler. A program that does not link the bridge can still call
`readline()` from `eval()`, which then reads a plain line from standard input; the other
functions are undefined there, as in a PHP build without the extension.

## Return values

`readline_add_history()`, `readline_clear_history()`,
`readline_completion_function()` and `readline_callback_handler_install()` always
return `true` (an invalid callback throws a `TypeError` instead).
`readline_callback_handler_remove()` returns `false` when no handler is installed,
and `readline_callback_read_char()` does nothing without one. `READLINE_LIB` is
`"readline"`.

## Known divergences

- Redirected input is read without echo or editing; see
  [Redirected input](#redirected-input).
- There is no `~/.inputrc`, no vi mode, no numeric arguments and no keyboard macros,
  and Alt-P, Alt-N (non-incremental history search) and Alt-X (`execute-named-command`)
  are not bound.
- A NUL byte that `readline_info('line_buffer', ...)` puts in the line is an ordinary
  character for the cursor and editing commands. GNU Readline's multibyte cursor
  motion stops at it, and a history search from after it can leave GNU's cursor past
  the end of the recalled line, where the next typed character is lost. The kill ring,
  yanks and history searches stop at it, as GNU's C strings do.
- `library_version` is `"8.3"`, the GNU Readline version whose behaviour the editor
  follows; no GNU Readline library is linked.
- The callable parameters are declared `mixed` and checked at run time with PHP's
  `TypeError` messages. Reflection shows the difference: `ReflectionFunction` reports
  `mixed` where PHP reports `callable`, and reports the functions as user functions
  (`isInternal()` is `false`).
- The stack trace of an exception raised by a `readline*` function, or rethrown from a
  completion or line handler, lists `__elephc_readline_*` helper frames before the
  frame of the function the program called.

## Compliance

The php-src `ext/readline/tests` cases that apply to a GNU Readline build are migrated
into ordinary Rust `#[test]` functions in `tests/codegen/readline_php_src.rs`, with
their PHP source and expectation inline. Two of them follow fixes php-src made after
8.5.10 for non-ASCII `pending_input` and `completion_append_character` bytes. The
libedit cases, the interactive shell (`php -a`) cases and the `open_basedir` cases do
not apply.

Terminal behaviour is tested through a pseudo-terminal in
`tests/codegen/readline_terminal.rs`: each session's screen is compared with the
screen of the same keystrokes sent to PHP 8.5.10 built with GNU Readline 8.3.

```bash
cargo test --test codegen_tests_ext readline
cargo test -p elephc-readline
```

<!-- elephc:generated:symbols:begin -->

## Functions {#functions}

Generated from the shared symbol catalog by `scripts/docs/gen_module_sections.py`; do not edit this section by hand. Each function links to its reference page.

| Function | Signature | Returns | AOT | eval() |
|---|---|---|:-:|:-:|
| [`readline()`](./builtins/io/readline.md) | `(?string $prompt = null): string|false` | `string|false` | ✓ | ✓ |
| [`readline_add_history()`](./builtins/io/readline_add_history.md) | `(string $prompt): bool` | `bool` | ✓ | ✓ |
| [`readline_callback_handler_install()`](./builtins/io/readline_callback_handler_install.md) | `(string $prompt, mixed $callback): bool` | `bool` | ✓ | ✓ |
| [`readline_callback_handler_remove()`](./builtins/io/readline_callback_handler_remove.md) | `(): bool` | `bool` | ✓ | ✓ |
| [`readline_callback_read_char()`](./builtins/io/readline_callback_read_char.md) | `(): void` | `void` | ✓ | ✓ |
| [`readline_clear_history()`](./builtins/io/readline_clear_history.md) | `(): bool` | `bool` | ✓ | ✓ |
| [`readline_completion_function()`](./builtins/io/readline_completion_function.md) | `(mixed $callback): bool` | `bool` | ✓ | ✓ |
| [`readline_info()`](./builtins/io/readline_info.md) | `(?string $var_name = null, $value = null): mixed` | `mixed` | ✓ | ✓ |
| [`readline_list_history()`](./builtins/io/readline_list_history.md) | `(): array` | `array` | ✓ | ✓ |
| [`readline_on_new_line()`](./builtins/io/readline_on_new_line.md) | `(): void` | `void` | ✓ | ✓ |
| [`readline_read_history()`](./builtins/io/readline_read_history.md) | `(?string $filename = null): bool` | `bool` | ✓ | ✓ |
| [`readline_redisplay()`](./builtins/io/readline_redisplay.md) | `(): void` | `void` | ✓ | ✓ |
| [`readline_write_history()`](./builtins/io/readline_write_history.md) | `(?string $filename = null): bool` | `bool` | ✓ | ✓ |

Constants: `READLINE_LIB`.

<!-- elephc:generated:symbols:end -->

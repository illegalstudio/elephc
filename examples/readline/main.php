<?php
// ext/readline: a small command shell with line editing, history and completion.
//
// Usage: ./main [history-file]
//
// On a terminal, the arrow keys, Ctrl-R and the other emacs keys edit the line, and
// Tab completes the command names. With redirected input (./main < commands.txt) the
// lines are read as they are, without echo. The history is loaded from the file given
// as the first argument and saved back to it on exit.

$commands = ['help', 'history', 'clear', 'echo', 'quit'];
$historyFile = $argc > 1 ? $argv[1] : null;

if ($historyFile !== null && file_exists($historyFile)) {
    readline_read_history($historyFile);
}

// The callback receives the word before the cursor and the offset where it starts,
// and returns the candidates. Only the first word of a line is a command.
readline_completion_function(function (string $word, int $start) use ($commands): array {
    if ($start > 0) {
        return [];
    }
    return array_values(array_filter($commands, fn (string $command): bool => str_starts_with($command, $word)));
});

echo "elephc shell, ", READLINE_LIB, " ", readline_info('library_version'), " compatible. Type 'help'.\n";

while (($line = readline("shell> ")) !== false) {
    $line = trim($line);
    if ($line === '') {
        continue;
    }
    readline_add_history($line);

    $parts = explode(' ', $line, 2);
    $command = $parts[0];
    $argument = count($parts) > 1 ? $parts[1] : '';

    if ($command === 'quit') {
        break;
    } elseif ($command === 'help') {
        echo "Commands: ", implode(', ', $commands), "\n";
    } elseif ($command === 'history') {
        foreach (readline_list_history() as $number => $entry) {
            echo str_pad((string) ($number + 1), 4, ' ', STR_PAD_LEFT), "  ", $entry, "\n";
        }
    } elseif ($command === 'clear') {
        readline_clear_history();
        echo "History cleared.\n";
    } elseif ($command === 'echo') {
        echo $argument, "\n";
    } else {
        echo "Unknown command: ", $command, "\n";
    }
}

if ($historyFile !== null) {
    readline_write_history($historyFile);
}
echo "Bye.\n";

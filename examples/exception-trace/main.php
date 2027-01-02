<?php
// exception-trace: turning exceptions into log text.
//
// Converting an exception to a string gives its class, message, location and
// stack trace, with the exceptions that caused it first. A subclass can
// replace that text with its own __toString(). getTrace() gives the same calls
// as arrays, for a log format of your own.

class ConfigException extends RuntimeException {}

class UserFacingException extends Exception {
    public function __toString(): string {
        return "Sorry: " . $this->getMessage();
    }
}

final class Settings {
    public function port(string $value): int {
        if (!is_numeric($value)) {
            throw new InvalidArgumentException("port is not a number", 22);
        }
        return (int) $value;
    }

    public function load(string $value): int {
        try {
            return $this->port($value);
        } catch (InvalidArgumentException $e) {
            throw new ConfigException("cannot load settings", 1, $e);
        }
    }
}

// Paths differ between machines, so print only the file name.
function logEntry(Stringable $entry): void {
    echo str_replace(__DIR__ . "/", "", (string) $entry), "\n\n";
}

$settings = new Settings();
echo "port ", $settings->load("8080"), "\n\n";

try {
    $settings->load("eighty");
} catch (ConfigException $e) {
    logEntry($e);
    echo "where it was thrown:\n", str_replace(__DIR__ . "/", "", $e->getTraceAsString()), "\n\n";
}

// One line per cause, with the calls that led to it, innermost first.
function shortLog(Throwable $error): void {
    for ($cause = $error; $cause !== null; $cause = $cause->getPrevious()) {
        $calls = [];
        foreach ($cause->getTrace() as $frame) {
            $calls[] = ($frame["class"] ?? "") . ($frame["type"] ?? "") . $frame["function"] . ":" . $frame["line"];
        }
        echo get_class($cause), " <- ", implode(" <- ", $calls), "\n";
    }
}

try {
    $settings->load("ninety");
} catch (ConfigException $e) {
    shortLog($e);
    echo "\n";
}

logEntry(new UserFacingException("please try again"));

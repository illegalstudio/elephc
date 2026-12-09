<?php

enum Color: int {
    case Red = 1;
    case Green = 2;
    case Blue = 3;
}

$picked = Color::tryFrom(4) ?? Color::Red;
echo $picked === Color::Red;
echo PHP_EOL;
echo Color::Green->value;
echo PHP_EOL;
echo count(Color::cases());
echo PHP_EOL;

// Every enum case exposes a read-only ->name (the case identifier);
// backed cases also expose ->value.
foreach (Color::cases() as $color) {
    echo $color->name, "=", $color->value, " ";
}
echo PHP_EOL;

// PHP permits keywords as case names. Their source spelling is preserved and
// case-sensitive, so Match and MATCH are two distinct cases.
enum ParserOutcome: string {
    case Default = "default";
    case Match = "match";
    case MATCH = "upper-match";
}

foreach (ParserOutcome::cases() as $outcome) {
    echo $outcome->name, "=", $outcome->value, " ";
}
echo PHP_EOL;

// A pure enum drives `match` exhaustively. (PHP 8.6 ships a built-in `SortDirection`
// with these two cases; this example declares its own so it runs on every profile.)
enum SortOrder {
    case Ascending;
    case Descending;
}

function sql_sort_keyword(SortOrder $direction): string {
    return match ($direction) {
        SortOrder::Ascending => "ASC",
        SortOrder::Descending => "DESC",
    };
}

echo sql_sort_keyword(SortOrder::Descending);
echo PHP_EOL;

// An enum case is a constant expression, so it can be the default of a declared
// property, a static property, a promoted constructor property, or a parameter.
// Every form stores the canonical singleton, so === against the case holds.
enum Level {
    case Low;
    case High;
}

class Config {
    public static Level $shared = Level::High;
    public Level $level = Level::Low;

    public function __construct(
        public Level $promoted = Level::High,
    ) {}
}

$config = new Config();
echo $config->level->name, " ",
     $config->promoted->name, " ",
     Config::$shared->name, " ",
     ($config->level === Level::Low ? "same" : "DIFF");
echo PHP_EOL;

// PHP 8.2+: a backed case value may be any constant expression, such as a
// global or class constant, a concatenation, or arithmetic, not only a literal.
const API_PREFIX = "/api/";

final class HttpCodes {
    const BASE_ERROR = 400;
}

enum Route: string {
    case Users = API_PREFIX . "users";
    case Orders = API_PREFIX . "orders";
}

enum Failure: int {
    case BadRequest = HttpCodes::BASE_ERROR;
    case NotFound = HttpCodes::BASE_ERROR + 4;
}

echo Route::Orders->value, " ", Failure::from(404)->name;

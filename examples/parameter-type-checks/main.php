<?php

// A small event dispatcher. Handlers are only known at run time and payloads come from JSON,
// so PHP checks, and where it can converts, every argument when the handler is called.

final class Money {
    public function __construct(public int $cents) {}
}

final class Handlers {
    public static function resize(?int $width, int|string $unit): string {
        return ($width ?? "auto") . " " . $unit;
    }

    public static function tag(string ...$tags): string {
        return implode("+", $tags);
    }

    public static function pay(Money $amount): string {
        return $amount->cents . " cents";
    }

    public static function each(iterable $items): string {
        $seen = 0;
        foreach ($items as $item) {
            $seen += $item;
        }
        return "sum $seen";
    }
}

function dispatch(string $handler, array $arguments): void {
    try {
        echo $handler, ": ", call_user_func_array("Handlers::$handler", $arguments), "\n";
    } catch (TypeError $e) {
        echo explode(", called in", $e->getMessage())[0], "\n";
    }
}

$payload = json_decode('{"width":"640","tags":["fast",2,1.5],"items":[1,2],"bad":"wide"}', true);

dispatch("resize", [$payload["width"], "px"]);
dispatch("resize", [null, 3]);
dispatch("resize", [$payload["bad"], "px"]);
dispatch("tag", $payload["tags"]);
dispatch("tag", ["ok", $payload["items"]]);
dispatch("pay", [new Money(250)]);
dispatch("pay", [250]);
dispatch("each", [$payload["items"]]);
dispatch("each", [$payload["bad"]]);

// The same rules hold for a direct call with a runtime-typed argument.
echo Handlers::resize($payload["width"], "px"), " ", Handlers::tag(...$payload["tags"]), "\n";

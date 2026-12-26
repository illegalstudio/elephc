<?php

// An override may append trailing optional parameters to the method it replaces.
// Callers typed against the narrower parent or interface still reach the override,
// which then sees its own defaults for the parameters they did not pass.
//
// An override may also accept more types than the method it replaces. The caller still passes
// the parent's type, and the override receives it as a value of its own wider type.

interface EventDispatcher {
    public function dispatch(object $event);
}

interface NamedEventDispatcher extends EventDispatcher {
    public function dispatch(object $event, ?string $eventName = null): object;
}

final class Event {
    public array $log = [];
}

final class Dispatcher implements NamedEventDispatcher {
    public function dispatch(object $event, ?string $eventName = null): object {
        $event->log[] = $eventName ?? get_class($event);
        return $event;
    }
}

abstract class Text {
    public function __construct(public string $value) {}

    abstract public function folded(): static;
}

final class Unicode extends Text {
    public function folded(bool $compat = true): static {
        return new static($compat ? strtolower($this->value) : $this->value);
    }
}

function notify(EventDispatcher $dispatcher, Event $event): void {
    $dispatcher->dispatch($event);
}

function fold(Text $text): string {
    return $text->folded()->value;
}

$event = new Event();
$dispatcher = new Dispatcher();
notify($dispatcher, $event);
$dispatcher->dispatch($event, "user.created");
echo implode(", ", $event->log) . "\n";

echo fold(new Unicode("HeLLo")) . " " . (new Unicode("HeLLo"))->folded(false)->value . "\n";

class Label {
    public function render(string $value): string {
        return "[" . $value . "]";
    }

    public static function wrap(int $value): string {
        return "<" . $value . ">";
    }

    public static function badge(int $count): string {
        return static::wrap($count);
    }
}

final class TypedLabel extends Label {
    public function render(mixed $value): string {
        return "[" . gettype($value) . ": " . json_encode($value) . "]";
    }

    public static function wrap(int|string|null $value): string {
        return "<" . ($value ?? "none") . " items>";
    }
}

function show(Label $label, string $value): string {
    return $label->render($value);
}

echo show(new Label(), "ok") . " " . show(new TypedLabel(), "ok") . "\n";
echo Label::badge(3) . " " . TypedLabel::badge(3) . " " . TypedLabel::wrap(null) . "\n";

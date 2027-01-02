<?php

declare(strict_types=1);

namespace Symfony\Component\String;

/**
 * elephc AOT SHIM — mirrors \Symfony\Component\String\AbstractString from
 * symfony/string 8.2.3. Type-resolution stub with loud-failure bodies; see
 * functions.php for the full compliance contract.
 *
 * Deviation (reflection-visible only, never executed in the target pipeline):
 * methods that are abstract in the real library are declared concrete here so
 * the stub subclasses stay empty; signatures mirror the real 8.2.3 API,
 * using the widest (UnicodeString) parameter types where the real hierarchy
 * widens them in subclasses.
 */
abstract class AbstractString implements \Stringable
{
    public function __construct(string $string = '')
    {
    }

    public function ignoreCase(): static
    {
        throw new \LogicException('elephc AOT shim: symfony/string is a type-resolution stub.');
    }

    public function indexOfLast(string|iterable|AbstractString $needle, int $offset = 0): ?int
    {
        throw new \LogicException('elephc AOT shim: symfony/string is a type-resolution stub.');
    }

    public function indexOf(string|iterable|AbstractString $needle, int $offset = 0): ?int
    {
        throw new \LogicException('elephc AOT shim: symfony/string is a type-resolution stub.');
    }

    public function equalsTo(string|iterable|AbstractString $string): bool
    {
        throw new \LogicException('elephc AOT shim: symfony/string is a type-resolution stub.');
    }

    public function wordwrap(int $width = 75, string $break = "\n", bool $cut = false): static
    {
        throw new \LogicException('elephc AOT shim: symfony/string is a type-resolution stub.');
    }

    public function toString(): string
    {
        throw new \LogicException('elephc AOT shim: symfony/string is a type-resolution stub.');
    }

    public function __toString(): string
    {
        throw new \LogicException('elephc AOT shim: symfony/string is a type-resolution stub.');
    }

    public function after(string|iterable $needle, bool $includeNeedle = false, int $offset = 0): static
    {
        throw new \LogicException('elephc AOT shim: symfony/string is a type-resolution stub.');
    }

    public function afterLast(string|iterable $needle, bool $includeNeedle = false, int $offset = 0): static
    {
        throw new \LogicException('elephc AOT shim: symfony/string is a type-resolution stub.');
    }

    public function before(string|iterable $needle, bool $includeNeedle = false, int $offset = 0): static
    {
        throw new \LogicException('elephc AOT shim: symfony/string is a type-resolution stub.');
    }

    public function beforeLast(string|iterable $needle, bool $includeNeedle = false, int $offset = 0): static
    {
        throw new \LogicException('elephc AOT shim: symfony/string is a type-resolution stub.');
    }

    public function ensureEnd(string $suffix): static
    {
        throw new \LogicException('elephc AOT shim: symfony/string is a type-resolution stub.');
    }

    public function ensureStart(string $prefix): static
    {
        throw new \LogicException('elephc AOT shim: symfony/string is a type-resolution stub.');
    }

    public function collapseWhitespace(): static
    {
        throw new \LogicException('elephc AOT shim: symfony/string is a type-resolution stub.');
    }

    public function repeat(int $multiplier): static
    {
        throw new \LogicException('elephc AOT shim: symfony/string is a type-resolution stub.');
    }

    public function toCodePointString(): CodePointString
    {
        throw new \LogicException('elephc AOT shim: symfony/string is a type-resolution stub.');
    }

    public function containsAny(string|iterable $needle): bool
    {
        throw new \LogicException('elephc AOT shim: symfony/string is a type-resolution stub.');
    }

    public function isEmpty(): bool
    {
        throw new \LogicException('elephc AOT shim: symfony/string is a type-resolution stub.');
    }

    public function kebab(): static
    {
        throw new \LogicException('elephc AOT shim: symfony/string is a type-resolution stub.');
    }

    public function truncate(int $length, string $ellipsis = '', bool|TruncateMode $cut = TruncateMode::Char): static
    {
        throw new \LogicException('elephc AOT shim: symfony/string is a type-resolution stub.');
    }

    public function append(string ...$suffix): static
    {
        throw new \LogicException('elephc AOT shim: symfony/string is a type-resolution stub.');
    }

    public function prepend(string ...$prefix): static
    {
        throw new \LogicException('elephc AOT shim: symfony/string is a type-resolution stub.');
    }

    public function chunk(int $length = 1): array
    {
        throw new \LogicException('elephc AOT shim: symfony/string is a type-resolution stub.');
    }

    public function folded(): static
    {
        throw new \LogicException('elephc AOT shim: symfony/string is a type-resolution stub.');
    }

    public function length(): int
    {
        throw new \LogicException('elephc AOT shim: symfony/string is a type-resolution stub.');
    }

    public function match(string $regexp, int $flags = 0, int $offset = 0): array
    {
        throw new \LogicException('elephc AOT shim: symfony/string is a type-resolution stub.');
    }

    public function replace(string $from, string $to): static
    {
        throw new \LogicException('elephc AOT shim: symfony/string is a type-resolution stub.');
    }

    public function reverse(): static
    {
        throw new \LogicException('elephc AOT shim: symfony/string is a type-resolution stub.');
    }

    public function snake(): static
    {
        throw new \LogicException('elephc AOT shim: symfony/string is a type-resolution stub.');
    }

    public function title(bool $allWords = false): static
    {
        throw new \LogicException('elephc AOT shim: symfony/string is a type-resolution stub.');
    }

    public function width(bool $ignoreAnsiDecoration = true): int
    {
        throw new \LogicException('elephc AOT shim: symfony/string is a type-resolution stub.');
    }

    public function camel(): static
    {
        throw new \LogicException('elephc AOT shim: symfony/string is a type-resolution stub.');
    }

    public function lower(): static
    {
        throw new \LogicException('elephc AOT shim: symfony/string is a type-resolution stub.');
    }

    public function upper(): static
    {
        throw new \LogicException('elephc AOT shim: symfony/string is a type-resolution stub.');
    }
}

<?php

declare(strict_types=1);

namespace Symfony\Component\Uid;

use DateTimeInterface;

/**
 * elephc AOT SHIM — mirrors \Symfony\Component\Uid\Ulid from symfony/uid
 * 8.2.3, referenced by flow-php's Flow\ETL\Functions\Ulid
 * (`SymfonyUlid::fromString($param)->toBase32()`, `new SymfonyUlid()`).
 *
 * Type-resolution stub with loud-failure bodies; see Uuid.php for the
 * compliance contract. Deviation (reflection-visible only): the real class
 * extends AbstractUid and implements TimeOrderedUidInterface; this stub
 * flattens that hierarchy onto Ulid directly.
 */
class Ulid
{
    public function __construct(?string $ulid = null)
    {
    }

    public static function fromString(string $ulid): static
    {
        throw new \LogicException('elephc AOT shim: symfony/uid is a type-resolution stub; install the real symfony/uid package to generate ULIDs.');
    }

    public static function generate(?DateTimeInterface $time = null): string
    {
        throw new \LogicException('elephc AOT shim: symfony/uid is a type-resolution stub; install the real symfony/uid package to generate ULIDs.');
    }

    public function toBase32(): string
    {
        throw new \LogicException('elephc AOT shim: symfony/uid is a type-resolution stub; install the real symfony/uid package to generate ULIDs.');
    }
}

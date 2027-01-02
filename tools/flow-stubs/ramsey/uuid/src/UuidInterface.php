<?php

declare(strict_types=1);

namespace Ramsey\Uuid;

/**
 * elephc AOT SHIM — mirrors \Ramsey\Uuid\UuidInterface from ramsey/uuid 4.10.0
 * (https://github.com/ramsey/uuid), which flow-php/types references as an
 * OPTIONAL integration (ramsey/uuid is not in flow-php/types' composer require
 * and is not installed in the reference vendor tree).
 *
 * Compliance notes:
 * - Only the surface flow-php references is mirrored: the type itself and
 *   toString(), the single method flow-php calls on a UuidInterface value
 *   (Flow\Types\Value\Uuid::__construct).
 * - In the target pipeline no Ramsey\Uuid object is ever instantiated (the
 *   package is absent from the reference environment), so no method of this
 *   interface executes; the stub exists to satisfy AOT closed-world type
 *   resolution of union types / instanceof / is_a checks.
 * - If a future pipeline instantiates real Ramsey UUIDs, this stub must be
 *   replaced by the real ramsey/uuid package and re-verified differentially.
 */
interface UuidInterface extends \Stringable
{
    /**
     * Returns the string representation of the UUID (RFC 4122 format).
     *
     * Mirrors ramsey/uuid 4.10.0 UuidInterface::toString().
     */
    public function toString(): string;
}

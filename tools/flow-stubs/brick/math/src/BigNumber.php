<?php

declare(strict_types=1);

namespace Brick\Math;

/**
 * elephc AOT SHIM — mirrors \Brick\Math\BigNumber from brick/math 1.0.0
 * (https://github.com/brick/math), the exact-arithmetic library flow-php/etl's
 * Flow\ETL\Foundation\Calculator\Calculator builds on. brick/math IS installed
 * in the reference vendor tree (1.0.0).
 *
 * Compliance notes:
 * - TYPE-RESOLUTION STUB with loud-failure bodies. The target pipeline
 *   (from_array -> filter -> withColumn -> groupBy -> aggregate(sum) with
 *   exact=false over int rows) never executes a Brick\Math operation:
 *   RunningSum uses native int/float Neumaier-compensated addition when
 *   exact=false, and Calculator::multiply() takes its native int fast path
 *   for |operands| <= 3037000499. Non-execution is proven empirically: every
 *   body below throws, so a byte-identical successful run vs php-cli (real
 *   brick/math) demonstrates no shim method ran in either environment.
 * - Hierarchy and signatures mirror brick/math 1.0.0 exactly (verified
 *   against the real package source). Notably 1.0.0 has NO
 *   hasNonZeroFractionalPart() — Calculator's method_exists() guard must see
 *   the same answer as the reference, so this shim deliberately omits it.
 * - Any pipeline that executes exact arithmetic (sum(..., exact: true),
 *   divide, modulus over strings, big operands) MUST NOT use this shim: swap
 *   in the real brick/math package and re-verify differentially.
 */
abstract readonly class BigNumber implements \JsonSerializable, \Stringable
{
    final public static function of(BigNumber|int|string $value): static
    {
        throw new \LogicException('elephc AOT shim: Brick\Math is a type-resolution stub; install the real brick/math package to execute exact arithmetic.');
    }

    final public function isZero(): bool
    {
        throw new \LogicException('elephc AOT shim: Brick\Math is a type-resolution stub; install the real brick/math package to execute exact arithmetic.');
    }

    final public function isNegative(): bool
    {
        throw new \LogicException('elephc AOT shim: Brick\Math is a type-resolution stub; install the real brick/math package to execute exact arithmetic.');
    }

    abstract public function getSign(): int;

    abstract public function toInt(): int;

    abstract public function toFloat(): float;

    abstract public function toString(): string;

    final public function jsonSerialize(): string
    {
        throw new \LogicException('elephc AOT shim: Brick\Math is a type-resolution stub; install the real brick/math package to execute exact arithmetic.');
    }

    final public function __toString(): string
    {
        throw new \LogicException('elephc AOT shim: Brick\Math is a type-resolution stub; install the real brick/math package to execute exact arithmetic.');
    }
}

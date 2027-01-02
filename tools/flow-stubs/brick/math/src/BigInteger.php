<?php

declare(strict_types=1);

namespace Brick\Math;

/**
 * elephc AOT SHIM — mirrors \Brick\Math\BigInteger from brick/math 1.0.0.
 * Type-resolution stub with loud-failure bodies; see BigNumber.php for the
 * full compliance contract. Signatures mirror the real 1.0.0 API.
 */
final readonly class BigInteger extends BigNumber
{
    public function mod(BigNumber|int|string $modulus): BigInteger
    {
        throw new \LogicException('elephc AOT shim: Brick\Math is a type-resolution stub; install the real brick/math package to execute exact arithmetic.');
    }

    public function getSign(): int
    {
        throw new \LogicException('elephc AOT shim: Brick\Math is a type-resolution stub; install the real brick/math package to execute exact arithmetic.');
    }

    public function toInt(): int
    {
        throw new \LogicException('elephc AOT shim: Brick\Math is a type-resolution stub; install the real brick/math package to execute exact arithmetic.');
    }

    public function toFloat(): float
    {
        throw new \LogicException('elephc AOT shim: Brick\Math is a type-resolution stub; install the real brick/math package to execute exact arithmetic.');
    }

    public function toString(): string
    {
        throw new \LogicException('elephc AOT shim: Brick\Math is a type-resolution stub; install the real brick/math package to execute exact arithmetic.');
    }
}

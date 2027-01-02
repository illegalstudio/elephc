<?php

declare(strict_types=1);

namespace Brick\Math\Exception;

use RuntimeException;

/**
 * elephc AOT SHIM — mirrors \Brick\Math\Exception\DivisionByZeroException from
 * brick/math 1.0.0 (flow's Calculator catches it and re-throws as
 * \DivisionByZeroError). Signatures mirror the real 1.0.0 API; see
 * BigNumber.php for the compliance contract.
 */
final class DivisionByZeroException extends RuntimeException implements MathException
{
    public function __construct(string $message)
    {
        parent::__construct($message);
    }

    public static function divisionByZero(): self
    {
        return new self('Division by zero.');
    }
}

<?php

declare(strict_types=1);

namespace Flow\Telemetry\Filter;

use Closure;
use Flow\Telemetry\Attributes;

/**
 * PROJECT-SIDE PATCH (elephc AOT): the original CompiledMatcher::build() compiles
 * the matcher expression to a PHP cache file and `require`s it at runtime — a
 * runtime-dynamic include an AOT compiler cannot support. This patch keeps the
 * public signature and returns flow's own interpreted fallback closure
 * (`$matcher->matches($attributes)`), which is the semantic reference path the
 * compiled cache merely optimizes. Verified: the basic pipeline never executes
 * CompiledMatcher::build() at runtime under php-cli (no flow_telemetry_filter_*
 * cache files are produced), so behavior is identical for this pipeline.
 *
 * Builds the closure that an {@see AttributeFilter} uses to evaluate its matcher.
 */
final class CompiledMatcher
{
    /**
     * Build the closure that evaluates the matcher against a single attribute set.
     *
     * @param int $cacheDirPermissions mode for the cache directory when it is created (octal, subject to umask)
     *
     * @return Closure(Attributes): bool true when the matcher matches
     */
    public static function build(Matcher $matcher, ?string $cacheDir, int $cacheDirPermissions = 0o700): Closure
    {
        return self::interpret($matcher);
    }

    /**
     * @return Closure(Attributes): bool
     */
    private static function interpret(Matcher $matcher): Closure
    {
        return static fn(Attributes $attributes): bool => $matcher->matches($attributes);
    }
}

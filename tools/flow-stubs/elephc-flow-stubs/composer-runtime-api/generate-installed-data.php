<?php

declare(strict_types=1);

/**
 * elephc AOT SHIM generator — emits the InstalledVersionsData provider class
 * from a project's composer metadata, mirroring what composer itself embeds
 * into vendor/composer/installed.php at install time.
 *
 * Usage:
 *   php generate-installed-data.php <project-root> [output-file]
 *
 * <project-root> must contain vendor/composer/installed.json (i.e. composer
 * install has been run there). The output file defaults to
 * src/InstalledVersionsData.php next to this script. Run it whenever the
 * project's composer state changes so the compiled binary answers
 * InstalledVersions queries exactly like php-cli with the real
 * composer-runtime-api would for that project.
 */

if ($argc < 2) {
    fwrite(STDERR, "usage: php generate-installed-data.php <project-root> [output-file]\n");
    exit(1);
}

$projectRoot = $argv[1];
$outputFile = $argv[2] ?? __DIR__ . '/src/InstalledVersionsData.php';
$installedJson = $projectRoot . '/vendor/composer/installed.json';

if (!is_file($installedJson)) {
    fwrite(STDERR, "error: no composer metadata at {$installedJson} (run composer install first)\n");
    exit(1);
}

$installed = json_decode((string) file_get_contents($installedJson), true);

if (!is_array($installed) || !isset($installed['packages'])) {
    fwrite(STDERR, "error: malformed installed.json\n");
    exit(1);
}

$devPackageNames = $installed['dev-package-names'] ?? [];
$versions = [];

foreach ($installed['packages'] as $package) {
    $entry = [
        'pretty_version' => $package['version'],
        'version' => $package['version_normalized'] ?? $package['version'],
        'reference' => $package['source']['reference'] ?? ($package['dist']['reference'] ?? null),
        'type' => $package['type'] ?? 'library',
        'install_path' => $package['install-path'] ?? null,
        'aliases' => $package['aliases'] ?? [],
        'dev_requirement' => in_array($package['name'], $devPackageNames, true),
    ];

    $versions[$package['name']] = $entry;
}

// The root package: composer includes it in `versions` and as `root`.
$rootComposerFile = $projectRoot . '/composer.json';
$rootName = 'unknown/root';
$rootPrettyVersion = '1.0.0+no-version-set';

if (is_file($rootComposerFile)) {
    $rootComposer = json_decode((string) file_get_contents($rootComposerFile), true);
    if (is_array($rootComposer)) {
        $rootName = $rootComposer['name'] ?? $rootName;
        if (isset($rootComposer['version'])) {
            $rootPrettyVersion = $rootComposer['version'];
        }
    }
}

$root = [
    'name' => $rootName,
    'pretty_version' => $rootPrettyVersion,
    'version' => $rootPrettyVersion,
    'reference' => null,
    'type' => 'library',
    'install_path' => null,
    'aliases' => [],
    'dev' => (bool) ($installed['dev'] ?? true),
];

$versions[$rootName] = [
    'pretty_version' => $rootPrettyVersion,
    'version' => $rootPrettyVersion,
    'reference' => null,
    'type' => 'library',
    'install_path' => null,
    'aliases' => [],
    'dev_requirement' => false,
];

$data = ['root' => $root, 'versions' => $versions];

$export = var_export($data, true);
$code = <<<PHP
<?php

declare(strict_types=1);

namespace Composer;

/**
 * elephc AOT SHIM — GENERATED FILE, do not edit by hand.
 * Regenerate with: php generate-installed-data.php <project-root>
 * Data source: <project-root>/vendor/composer/installed.json (project root: {$projectRoot})
 */
final class InstalledVersionsData
{
    public static function data(): array
    {
        return {$export};
    }
}

PHP;

if (file_put_contents($outputFile, $code) === false) {
    fwrite(STDERR, "error: cannot write {$outputFile}\n");
    exit(1);
}

echo "wrote {$outputFile} (" . count($versions) . " packages)\n";

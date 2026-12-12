<?php

// This example is a scan fixture: `elephc scan examples/scan/main.php` reports the
// managed native package a full `elephc build` requires (curl), exits 2 under
// `--fail-on=advisory`, and shows the attributed call site.

function fetch_page(string $url)
{
    $handle = curl_init($url);
    curl_setopt($handle, CURLOPT_RETURNTRANSFER, true);
    return curl_exec($handle);
}

echo fetch_page('https://elephc.dev/'), PHP_EOL;

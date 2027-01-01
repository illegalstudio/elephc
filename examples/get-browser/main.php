<?php
// Classifies user agents with get_browser() and the browscap file beside this program, which
// elephc.toml names through the browscap directive. The file is read once, when the program
// starts; run the program from this directory:
//
//   cd examples/get-browser && ./main
//   HTTP_USER_AGENT="Mozilla/5.0 (X11; Linux x86_64) Gecko/20100101 Firefox/121.0" ./main
//
// Without an argument, get_browser() reads $_SERVER['HTTP_USER_AGENT'].

$agents = [
    "Mozilla/5.0 (X11; Linux x86_64; rv:121.0) Gecko/20100101 Firefox/121.0",
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:120.0) Gecko/20100101 Firefox/120.0",
    "Mozilla/5.0 (iPhone; CPU iPhone OS 17_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.1 Mobile/15E148 Safari/604.1",
    "Mozilla/5.0 (compatible; Googlebot/2.1; +http://www.google.com/bot.html)",
    "curl/8.5.0",
];

// Describes one browser in a line: name, platform, device and kind. A section without a parent
// has only its own keys, so every capability may be missing.
function describe(array $browser): string
{
    $kind = match ("1") {
        $browser["crawler"] ?? "" => "crawler",
        $browser["ismobiledevice"] ?? "" => "mobile",
        default => "desktop",
    };
    return sprintf("%-16s %-8s %-13s %s", $browser["browser"], $browser["platform"] ?? "-", $browser["device_type"] ?? "-", $kind);
}

foreach ($agents as $agent) {
    $browser = get_browser($agent, true);
    echo describe($browser), "  <- ", $browser["browser_name_pattern"], "\n";
}

if (isset($_SERVER["HTTP_USER_AGENT"])) {
    $browser = get_browser();
    echo "\nThis environment: ", $browser->browser, " on ", $browser->platform ?? "an unknown platform", "\n";
}

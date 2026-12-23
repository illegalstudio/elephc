<?php
#[Export]
function browser(string $agent): string {
    $found = get_browser($agent, true);
    return $found === false ? "false" : $found["browser"];
}

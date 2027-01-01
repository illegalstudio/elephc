<?php

// A contact list filtered the way a search box does: ignoring case, in any script.
// Case mapping over values typed `string` is all this program asks of mbstring, so the
// binary carries the Unicode case tables and nothing else from the extension.

function name_matches(string $name, string $query): bool
{
    return mb_stripos($name, $query) !== false;
}

/** @return list<string> */
function matching_contacts(array $contacts, string $query): array
{
    $matches = [];
    foreach ($contacts as $name) {
        if (name_matches($name, $query)) {
            $matches[] = $name;
        }
    }
    return $matches;
}

function contact_card(string $name): string
{
    return mb_strtoupper($name) . " | " . mb_convert_case($name, MB_CASE_TITLE) . " | " . mb_strtolower($name);
}

$contacts = [
    "Élodie Çelik",
    "Jürgen Straße",
    "ΌΛΓΑ ΠΑΠΠΑΣ",
    "Søren Ångström",
    "Zoë O'Neil",
];

// The search folds one character to one character, so "ß" does not match "SS".
foreach (["çe", "STRASSE", "straße", "παππασ", "ång"] as $query) {
    $matches = matching_contacts($contacts, $query);
    echo "Search \"", $query, "\": ", $matches === [] ? "nothing" : implode(", ", $matches), "\n";
}

// Conversion uses the full mappings: "ß" grows to "SS", and a Greek sigma that ends a
// word becomes "ς".
echo "\n";
foreach ($contacts as $name) {
    echo contact_card($name), "\n";
}

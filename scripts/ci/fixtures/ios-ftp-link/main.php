<?php

function ios_ftp_probe(string $host): bool {
    $ftp = ftp_connect($host, 21, 1);
    if ($ftp === false) {
        return false;
    }
    return ftp_close($ftp);
}

#[Export]
function ios_ftp_link_smoke(): int {
    return 0;
}

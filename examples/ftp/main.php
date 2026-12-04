<?php
// ext/ftp: connect, log in, list a directory and download a file.
//
// Usage: ./main <host[:port]> [user] [password] [remote-file] [ftps]
//
// Without arguments the program prints its usage and exits, so it builds and runs
// without a server. A fifth argument of "ftps" negotiates TLS with AUTH TLS before
// logging in, as ftp_ssl_connect() does in PHP.

if ($argc < 2) {
    echo "Usage: ", $argv[0], " <host[:port]> [user] [password] [remote-file] [ftps]\n";
    echo "Example: ", $argv[0], " ftp.example.org anonymous guest@example.org README\n";
    exit(0);
}

// ftp_connect() returns FTP\Connection or false. Checking the class narrows the value,
// so the rest of the program passes a typed connection around.
function connect(string $host, int $port, bool $secure): ?FTP\Connection
{
    $ftp = $secure ? ftp_ssl_connect($host, $port, 10) : ftp_connect($host, $port, 10);
    if (!$ftp instanceof FTP\Connection) {
        return null;
    }
    return $ftp;
}

// A non-blocking transfer returns after every chunk, which leaves room to report
// progress (or to do other work) between two ftp_nb_continue() calls.
function download(FTP\Connection $ftp, string $remote, string $local): bool
{
    $status = ftp_nb_get($ftp, $local, $remote, FTP_BINARY);
    $steps = 0;
    while ($status === FTP_MOREDATA) {
        $steps++;
        $status = ftp_nb_continue($ftp);
    }
    if ($status !== FTP_FINISHED) {
        return false;
    }
    echo "Downloaded ", $remote, " (", filesize($local), " bytes, ", $steps, " steps)\n";
    return true;
}

$target = explode(":", $argv[1], 2);
$host = $target[0];
$port = count($target) === 2 ? (int) $target[1] : 21;
$user = $argc > 2 ? $argv[2] : "anonymous";
$password = $argc > 3 ? $argv[3] : "guest@example.org";
$remote = $argc > 4 ? $argv[4] : "";
$secure = $argc > 5 && $argv[5] === "ftps";

$ftp = connect($host, $port, $secure);
if ($ftp === null) {
    echo "Could not connect to ", $host, ":", $port, "\n";
    exit(1);
}
if (!@ftp_login($ftp, $user, $password)) {
    echo "Login failed for ", $user, "\n";
    ftp_close($ftp);
    exit(1);
}

// Passive mode lets the client open the data connection, which is what works from
// behind a firewall or NAT.
ftp_pasv($ftp, true);

echo "System: ", ftp_systype($ftp), "\n";
echo "Directory: ", ftp_pwd($ftp), "\n";

$names = ftp_nlist($ftp, ".");
if ($names === false) {
    echo "Could not list the directory\n";
} else {
    echo count($names), " entries\n";
    foreach ($names as $name) {
        echo "  ", $name, "\n";
    }
}

if ($remote !== "") {
    $local = sys_get_temp_dir() . "/elephc-ftp-" . basename($remote);
    if (!download($ftp, $remote, $local)) {
        echo "Could not download ", $remote, "\n";
    }
    if (file_exists($local)) {
        unlink($local);
    }
}

ftp_close($ftp);

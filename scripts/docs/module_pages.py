"""Which hand-written docs/php page documents each PHP module.

Shared by gen_module_sections.py (which writes the generated symbol sections into these
pages) and gen_php_comparison.py (which links each module row to that section).
"""
from __future__ import annotations

# PHP module (as the shared catalog spells it) -> page under docs/php/.
MODULE_PAGES: dict[str, str] = {
    "bcmath": "bcmath.md",
    "cairo": "image.md",
    "calendar": "calendar.md",
    "curl": "curl.md",
    "date": "datetime.md",
    "dom": "dom-html.md",
    "exif": "image.md",
    "gd": "image.md",
    "fileinfo": "fileinfo.md",
    "filter": "filter.md",
    "ftp": "ftp.md",
    "gmagick": "image.md",
    "iconv": "iconv.md",
    "imagick": "image.md",
    "intl": "intl.md",
    "mysqli": "mysqli.md",
    "pcntl": "pcntl.md",
    "pcre": "regex.md",
    "pgsql": "pgsql.md",
    "pdo": "pdo.md",
    "pdo_dblib": "pdo.md",
    "pdo_firebird": "pdo.md",
    "pdo_ibm": "pdo.md",
    "pdo_mysql": "pdo.md",
    "pdo_odbc": "pdo.md",
    "pdo_pgsql": "pdo.md",
    "pdo_sqlite": "pdo.md",
    "posix": "pcntl.md",
    "readline": "readline.md",
    "session": "sessions.md",
    "spl": "spl.md",
    "simplexml": "xml.md",
    "sysvmsg": "sysv.md",
    "sysvsem": "sysv.md",
    "sysvshm": "sysv.md",
    "tokenizer": "tokenizer.md",
    "xml": "xml.md",
    "tidy": "tidy.md",
    "xmlwriter": "xml.md",
    "zend opcache": "opcache.md",
}

BEGIN_MARKER = "<!-- elephc:generated:symbols:begin -->"
END_MARKER = "<!-- elephc:generated:symbols:end -->"
SECTION_ANCHOR = "functions"

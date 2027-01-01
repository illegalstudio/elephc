//! Purpose:
//! Holds the text of PHP 8.5's `phpcredits()` as the CLI prints it, section by section.
//!
//! Called from:
//! - `crate::builtins::system::phpcredits` during EIR lowering.
//!
//! Key details:
//! - php-src's credits are static: `credits_ext.h` and `credits_sapi.h` list every bundled
//!   extension and SAPI whatever the build links, so the text does not depend on the program.
//! - The text form is php-src's `phpinfo_as_text` rendering: each table starts with an empty
//!   line, a one-column header and its row print on their own lines, a spanning header is
//!   centred in 74 columns (`php_info_print_table_colspan_header()`), and a row prints as
//!   `name => value`.
//! - `CREDITS_FULLPAGE` adds only HTML, so it prints nothing here.

/// One credits table.
enum Block {
    /// A one-column table: its header and its single row.
    Title(&'static str, &'static str),
    /// A table under a spanning header, with `(name, value)` rows.
    Table(&'static str, &'static [(&'static str, &'static str)]),
}

/// php-src's heading of every `phpcredits()` output.
pub(crate) const HEADER: &str = "PHP Credits\n";

/// The sections in php-src's print order, with the flag bit that selects each.
const SECTIONS: [(i64, &[Block]); 7] =
    [(1, GROUP), (2, GENERAL), (4, SAPI), (8, MODULES), (16, DOCS), (64, QA), (128, WEB)];

/// Returns the flag bit and the text of every section, in print order.
pub(crate) fn sections() -> Vec<(i64, String)> {
    SECTIONS.iter().map(|(bit, blocks)| (*bit, render(blocks))).collect()
}

/// Returns the complete output of `phpcredits($flags)` for flags known at compile time.
pub(crate) fn render_flags(flags: i64) -> String {
    let mut text = HEADER.to_string();
    for (bit, blocks) in SECTIONS {
        if flags & bit != 0 {
            text.push_str(&render(blocks));
        }
    }
    text
}

/// Renders one section in php-src's text form.
fn render(blocks: &[Block]) -> String {
    let mut text = String::new();
    for block in blocks {
        text.push('\n');
        match block {
            Block::Title(header, row) => {
                text.push_str(header);
                text.push('\n');
                text.push_str(row);
                text.push('\n');
            }
            Block::Table(header, rows) => {
                let pad = " ".repeat(74usize.saturating_sub(header.len()) / 2);
                text.push_str(&pad);
                text.push_str(header);
                text.push_str(&pad);
                text.push('\n');
                for (name, value) in rows.iter() {
                    text.push_str(name);
                    text.push_str(" => ");
                    text.push_str(value);
                    text.push('\n');
                }
            }
        }
    }
    text
}

/// The `CREDITS_GROUP` section.
const GROUP: &[Block] = &[
    Block::Title(
        "PHP Group",
        "Thies C. Arntzen, Stig Bakken, Shane Caraveo, Andi Gutmans, Rasmus Lerdorf, Sam Ruby, Sascha Schumann, Zeev Suraski, Jim Winstead, Andrei Zmievski",
    ),
];

/// The `CREDITS_GENERAL` section.
const GENERAL: &[Block] = &[
    Block::Title("Language Design & Concept", "Andi Gutmans, Rasmus Lerdorf, Zeev Suraski, Marcus Boerger"),
    Block::Table(
        "PHP Authors",
        &[
            ("Contribution", "Authors"),
            (
                "Zend Scripting Language Engine",
                "Andi Gutmans, Zeev Suraski, Stanislav Malyshev, Marcus Boerger, Dmitry Stogov, Xinchen Hui, Nikita Popov",
            ),
            ("Extension Module API", "Andi Gutmans, Zeev Suraski, Andrei Zmievski"),
            (
                "UNIX Build and Modularization",
                "Stig Bakken, Sascha Schumann, Jani Taskinen, Peter Kokot",
            ),
            (
                "Windows Support",
                "Shane Caraveo, Zeev Suraski, Wez Furlong, Pierre-Alain Joye, Anatol Belski, Kalle Sommer Nielsen",
            ),
            ("Server API (SAPI) Abstraction Layer", "Andi Gutmans, Shane Caraveo, Zeev Suraski"),
            ("Streams Abstraction Layer", "Wez Furlong, Sara Golemon"),
            (
                "PHP Data Objects Layer",
                "Wez Furlong, Marcus Boerger, Sterling Hughes, George Schlossnagle, Ilia Alshanetsky",
            ),
            ("Output Handler", "Zeev Suraski, Thies C. Arntzen, Marcus Boerger, Michael Wallner"),
            ("Consistent 64 bit support", "Anthony Ferrara, Anatol Belski"),
        ],
    ),
];

/// The `CREDITS_SAPI` section.
const SAPI: &[Block] = &[
    Block::Table(
        "SAPI Modules",
        &[
            ("Contribution", "Authors"),
            ("Apache 2 Handler", "Ian Holsman, Justin Erenkrantz (based on Apache 2 Filter code)"),
            ("CGI / FastCGI", "Rasmus Lerdorf, Stig Bakken, Shane Caraveo, Dmitry Stogov"),
            (
                "CLI",
                "Edin Kadribasic, Marcus Boerger, Johannes Schlueter, Moriyoshi Koizumi, Xinchen Hui",
            ),
            ("Embed", "Edin Kadribasic"),
            (
                "FastCGI Process Manager",
                "Andrei Nigmatulin, dreamcat4, Antony Dovgal, Jerome Loyet",
            ),
            ("litespeed", "George Wang"),
            ("phpdbg", "Felipe Pena, Joe Watkins, Bob Weinand"),
        ],
    ),
];

/// The `CREDITS_MODULES` section.
const MODULES: &[Block] = &[
    Block::Table(
        "Module Authors",
        &[
            ("Module", "Authors"),
            ("BC Math", "Andi Gutmans"),
            ("Bzip2", "Sterling Hughes"),
            ("Calendar", "Shane Caraveo, Colin Viebrock, Hartmut Holzgraefe, Wez Furlong"),
            ("COM and .Net", "Wez Furlong"),
            ("ctype", "Hartmut Holzgraefe"),
            ("cURL", "Sterling Hughes"),
            ("Date/Time Support", "Derick Rethans"),
            ("DB-LIB (MS SQL, Sybase)", "Wez Furlong, Frank M. Kromann, Adam Baratz"),
            ("DBA", "Sascha Schumann, Marcus Boerger"),
            ("DOM", "Christian Stocker, Rob Richards, Marcus Boerger, Nora Dossche"),
            ("enchant", "Pierre-Alain Joye, Ilia Alshanetsky"),
            ("EXIF", "Rasmus Lerdorf, Marcus Boerger"),
            ("FFI", "Dmitry Stogov"),
            (
                "fileinfo",
                "Ilia Alshanetsky, Pierre Alain Joye, Scott MacVicar, Derick Rethans, Anatol Belski",
            ),
            ("Firebird driver for PDO", "Ard Biesheuvel"),
            ("FTP", "Stefan Esser, Andrew Skalski"),
            (
                "GD imaging",
                "Rasmus Lerdorf, Stig Bakken, Jim Winstead, Jouni Ahto, Ilia Alshanetsky, Pierre-Alain Joye, Marcus Boerger, Mark Randall",
            ),
            ("GetText", "Alex Plotnick"),
            ("GNU GMP support", "Stanislav Malyshev"),
            ("Iconv", "Rui Hirokawa, Stig Bakken, Moriyoshi Koizumi"),
            ("Input Filter", "Rasmus Lerdorf, Derick Rethans, Pierre-Alain Joye, Ilia Alshanetsky"),
            (
                "Internationalization",
                "Ed Batutis, Vladimir Iordanov, Dmitry Lakhtyuk, Stanislav Malyshev, Vadim Savchuk, Kirti Velankar",
            ),
            ("JSON", "Jakub Zelenka, Omar Kilani, Scott MacVicar"),
            ("LDAP", "Amitay Isaacs, Eric Warnke, Rasmus Lerdorf, Gerrit Thomson, Stig Venaas"),
            (
                "LIBXML",
                "Christian Stocker, Rob Richards, Marcus Boerger, Wez Furlong, Shane Caraveo",
            ),
            ("Multibyte String Functions", "Tsukada Takuya, Rui Hirokawa"),
            (
                "MySQL driver for PDO",
                "George Schlossnagle, Wez Furlong, Ilia Alshanetsky, Johannes Schlueter",
            ),
            ("MySQLi", "Zak Greant, Georg Richter, Andrey Hristov, Ulf Wendel"),
            ("MySQLnd", "Andrey Hristov, Ulf Wendel, Georg Richter, Johannes Schlüter"),
            ("ODBC driver for PDO", "Wez Furlong"),
            ("ODBC", "Stig Bakken, Andreas Karajannis, Frank M. Kromann, Daniel R. Kalowsky"),
            (
                "Opcache",
                "Andi Gutmans, Zeev Suraski, Stanislav Malyshev, Dmitry Stogov, Xinchen Hui",
            ),
            ("OpenSSL", "Stig Venaas, Wez Furlong, Sascha Kettler, Scott MacVicar, Eliot Lear"),
            ("pcntl", "Jason Greene, Arnaud Le Blanc"),
            ("Perl Compatible Regexps", "Andrei Zmievski"),
            ("PHP Archive", "Gregory Beaver, Marcus Boerger"),
            (
                "PHP Data Objects",
                "Wez Furlong, Marcus Boerger, Sterling Hughes, George Schlossnagle, Ilia Alshanetsky",
            ),
            (
                "PHP hash",
                "Sara Golemon, Rasmus Lerdorf, Stefan Esser, Michael Wallner, Scott MacVicar",
            ),
            ("Posix", "Kristian Koehntopp"),
            ("PostgreSQL driver for PDO", "Edin Kadribasic, Ilia Alshanetsky"),
            ("PostgreSQL", "Jouni Ahto, Zeev Suraski, Yasuo Ohgaki, Chris Kings-Lynne"),
            (
                "random",
                "Go Kudo, Tim Düsterhus, Guilliam Xavier, Christoph M. Becker, Jakub Zelenka, Bob Weinand, Máté Kocsis, and Original RNG implementators",
            ),
            ("Readline", "Thies C. Arntzen"),
            (
                "Reflection",
                "Marcus Boerger, Timm Friebe, George Schlossnagle, Andrei Zmievski, Johannes Schlueter",
            ),
            ("Sessions", "Sascha Schumann, Andrei Zmievski"),
            ("Shared Memory Operations", "Slava Poliakov, Ilia Alshanetsky"),
            ("SimpleXML", "Sterling Hughes, Marcus Boerger, Rob Richards"),
            (
                "SNMP",
                "Rasmus Lerdorf, Harrie Hazewinkel, Mike Jackson, Steven Lawrance, Johann Hanne, Boris Lytochkin",
            ),
            ("SOAP", "Brad Lafountain, Shane Caraveo, Dmitry Stogov"),
            ("Sockets", "Chris Vandomelen, Sterling Hughes, Daniel Beulshausen, Jason Greene"),
            ("Sodium", "Frank Denis"),
            ("SPL", "Marcus Boerger, Etienne Kneuss"),
            ("SQLite 3.x driver for PDO", "Wez Furlong"),
            ("SQLite3", "Scott MacVicar, Ilia Alshanetsky, Brad Dewar"),
            ("System V Message based IPC", "Wez Furlong"),
            ("System V Semaphores", "Tom May"),
            ("System V Shared Memory", "Christian Cartus"),
            ("tidy", "John Coggeshall, Ilia Alshanetsky"),
            ("tokenizer", "Andrei Zmievski, Johannes Schlueter"),
            (
                "uri",
                "Máté Kocsis, Tim Düsterhus, Ignace Nyamagana Butera, Arnaud Le Blanc, Dennis Snell, Nora Dossche, Nicolas Grekas",
            ),
            ("XML", "Stig Bakken, Thies C. Arntzen, Sterling Hughes"),
            ("XMLReader", "Rob Richards"),
            ("XMLWriter", "Rob Richards, Pierre-Alain Joye"),
            ("XSL", "Christian Stocker, Rob Richards"),
            ("Zip", "Pierre-Alain Joye, Remi Collet"),
            (
                "Zlib",
                "Rasmus Lerdorf, Stefan Roehrich, Zeev Suraski, Jade Nicoletti, Michael Wallner",
            ),
        ],
    ),
];

/// The `CREDITS_DOCS` section.
const DOCS: &[Block] = &[
    Block::Table(
        "PHP Documentation",
        &[
            (
                "Authors",
                "Mehdi Achour, Friedhelm Betz, Antony Dovgal, Nuno Lopes, Hannes Magnusson, Philip Olson, Georg Richter, Damien Seguy, Jakub Vrana, Adam Harvey",
            ),
            ("Editor", "Peter Cowburn"),
            ("User Note Maintainers", "Daniel P. Brown, Thiago Henrique Pojda"),
            (
                "Other Contributors",
                "Previously active authors, editors and other contributors are listed in the manual.",
            ),
        ],
    ),
];

/// The `CREDITS_QA` section.
const QA: &[Block] = &[
    Block::Title(
        "PHP Quality Assurance Team",
        "Ilia Alshanetsky, Joerg Behrens, Antony Dovgal, Stefan Esser, Moriyoshi Koizumi, Magnus Maatta, Sebastian Nohn, Derick Rethans, Melvyn Sopacua, Pierre-Alain Joye, Dmitry Stogov, Felipe Pena, David Soria Parra, Stanislav Malyshev, Julien Pauli, Stephen Zarkos, Anatol Belski, Remi Collet, Ferenc Kovacs",
    ),
];

/// The websites section, php-src's `PHP_CREDITS_WEB`, which has no PHP constant.
const WEB: &[Block] = &[
    Block::Table(
        "Websites and Infrastructure team",
        &[
            (
                "PHP Websites Team",
                "Rasmus Lerdorf, Hannes Magnusson, Philip Olson, Lukas Kahwe Smith, Pierre-Alain Joye, Kalle Sommer Nielsen, Peter Cowburn, Adam Harvey, Ferenc Kovacs, Levi Morrison",
            ),
            ("Event Maintainers", "Damien Seguy, Daniel P. Brown"),
            ("Network Infrastructure", "Daniel P. Brown"),
            ("Windows Infrastructure", "Alex Schoenmaker"),
        ],
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    /// Verifies the section sizes and the spanning-header padding against PHP 8.5.13.
    #[test]
    fn credits_sections_match_php() {
        let sizes: Vec<(i64, usize)> =
            sections().iter().map(|(bit, text)| (*bit, text.len())).collect();
        assert_eq!(sizes, [(1, 158), (2, 986), (4, 532), (8, 3975), (16, 423), (64, 330), (128, 398)]);
        assert_eq!(render_flags(4_294_967_295).len(), HEADER.len() + 6802);
        assert_eq!(render_flags(32), HEADER);
        assert!(render_flags(4).contains(
            "\n                               SAPI Modules                               \n"
        ));
    }
}

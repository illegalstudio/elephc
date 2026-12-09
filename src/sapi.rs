//! The compile-time SAPI, published once per compilation and consulted by the front end.
//!
//! `--web` decides more than the process entry point. PHP's own front end behaves differently
//! per SAPI *before a single token is scanned*: the CLI removes a leading `#!` line from every
//! file it compiles, and a web SAPI emits those bytes as inline HTML like any other text before
//! `<?php`. Measured on php 8.5.10, on a file spelling `#!/usr/bin/env php` then
//! `<?php echo "hi\n";`:
//!
//! ```text
//!                       primary script      included file
//!   php file.php        hi                  hi              <- the line is gone
//!   php -S (both)       #!/usr/bin/env php  #!/usr/bin/env php
//!                       hi                  hi              <- the line is output
//! ```
//!
//! So the rule is not "the first file" -- it is the SAPI, for the whole compilation. Every PHP
//! CLI entry point carries that line (`bin/console`, `phpunit`, `composer`), which is why this is
//! a standard-PHP concern and not a framework one.
//!
//! Held thread-locally, like `source`'s parse mode, because one test process compiles both `--web`
//! and CLI programs and a process-global would let them overwrite each other. `pipeline::compile`
//! publishes it on the dedicated compile thread that then owns the whole front end.

/// Publishes the compile mode for this thread's front end.
///
/// The state lives in the syntax crate (`elephc_chopper::syntax::sapi`), which scans the files and
/// must know the mode before the first token; this module is the compiler's name for it.
pub(crate) fn set_web(web: bool) {
    elephc_chopper::syntax::sapi::set_web(web);
}

/// Returns the compile mode published for this thread's front end.
pub(crate) fn is_web() -> bool {
    elephc_chopper::syntax::sapi::is_web()
}

/// Whether a leading `#!` line is removed from every compiled file, as PHP's CLI does.
#[allow(dead_code)]
pub(crate) fn skips_leading_shebang() -> bool {
    elephc_chopper::syntax::sapi::skips_leading_shebang()
}

/// Splits a leading shebang line off `source` when this compile mode removes it.
#[allow(dead_code)]
pub(crate) fn strip_leading_shebang(source: &str) -> (&str, usize) {
    elephc_chopper::syntax::sapi::strip_leading_shebang(source)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verifies the CLI answer removes the whole line, newline included, and moves to line 2.
    #[test]
    fn cli_removes_the_shebang_line_and_keeps_the_numbering() {
        set_web(false);
        assert_eq!(
            strip_leading_shebang("#!/usr/bin/env php\n<?php\n"),
            ("<?php\n", 2)
        );
        assert_eq!(strip_leading_shebang("#!/usr/bin/env php"), ("", 1));
    }

    /// Verifies a web compile leaves the bytes alone, so they are echoed as inline HTML.
    #[test]
    fn a_web_compile_keeps_the_shebang_bytes() {
        set_web(true);
        let source = "#!/usr/bin/env php\n<?php\n";
        assert_eq!(strip_leading_shebang(source), (source, 1));
        set_web(false);
    }

    /// Verifies only a leading `#!` is a shebang: the same spelling later in the file is a comment.
    #[test]
    fn only_the_first_two_bytes_make_a_shebang() {
        set_web(false);
        let source = "<?php\n#!/usr/bin/env php\n";
        assert_eq!(strip_leading_shebang(source), (source, 1));
    }
}

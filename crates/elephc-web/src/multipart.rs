//! Purpose:
//! A minimal, binary-safe `multipart/form-data` (RFC 7578) body parser. Splits a
//! request body into named parts — text fields and file uploads — backing `$_POST`
//! and `$_FILES` under `--web`.
//!
//! Called from:
//! - `crate::uploads` (lazily, on the first `elephc_web_multipart_*` getter
//!   call for the current request).
//!
//! Key details:
//! - The body is treated as raw bytes (file uploads are binary); only the part
//!   headers are interpreted as ASCII. Part contents are borrowed from the body,
//!   never copied.
//! - The boundary comes from the `Content-Type: multipart/form-data; boundary=…`
//!   header. A part with a `filename` is a file upload; otherwise it is a field.
//! - The scan is bounded: it stops after `max_parts` parts (php's
//!   `max_multipart_body_parts`), and a part whose header block exceeds
//!   [`MAX_PART_HEADER_BYTES`] is skipped without being interpreted, so a hostile
//!   body costs time proportional to the bound, not to its size.

/// Largest part header block, in bytes, that is interpreted. A part with a longer
/// block is counted but skipped: real clients send a few hundred bytes.
pub(crate) const MAX_PART_HEADER_BYTES: usize = 16 * 1024;

/// One parsed multipart part, borrowing its content from the request body.
pub(crate) struct Part<'a> {
    /// The `name="…"` from Content-Disposition, if present.
    pub name: Option<String>,
    /// The `filename="…"` from Content-Disposition, if present (file upload).
    pub filename: Option<String>,
    /// The part's `Content-Type`, or empty.
    pub content_type: String,
    /// The raw part body (binary-safe).
    pub content: &'a [u8],
}

/// The result of a bounded multipart scan.
pub(crate) struct Scan<'a> {
    /// The interpretable parts, in body order.
    pub parts: Vec<Part<'a>>,
    /// True when the scan stopped because more than `max_parts` parts followed.
    pub truncated: bool,
    /// php's message when the content type names no usable boundary.
    pub error: Option<&'static str>,
}

/// Scans `body` as `multipart/form-data` using the boundary in `content_type`,
/// looking at no more than `max_parts` parts (malformed ones included). Returns
/// an empty scan if the content type is not multipart or has no boundary.
pub(crate) fn parse<'a>(body: &'a [u8], content_type: &str, max_parts: usize) -> Scan<'a> {
    let mut scan = Scan {
        parts: Vec::new(),
        truncated: false,
        error: None,
    };
    if !content_type.to_ascii_lowercase().contains("multipart/form-data") {
        return scan;
    }
    let boundary = match boundary(content_type) {
        Ok(boundary) => boundary,
        Err(message) => {
            scan.error = Some(message);
            return scan;
        }
    };
    let delim = format!("--{}", boundary).into_bytes();
    let mut positions = memchr::memmem::find_iter(body, &delim);
    let Some(mut previous) = positions.next() else {
        return scan;
    };
    let mut seen = 0usize;
    for next in positions {
        seen += 1;
        if seen > max_parts {
            scan.truncated = true;
            break;
        }
        let seg = &body[previous + delim.len()..next];
        previous = next;
        // Each segment starts with CRLF (after the delimiter) and ends with CRLF
        // (before the next delimiter); strip both before parsing the part.
        let seg = strip_prefix(seg, b"\r\n");
        let seg = strip_suffix(seg, b"\r\n");
        if let Some(part) = parse_part(seg) {
            scan.parts.push(part);
        }
    }
    scan
}

/// Reads the boundary out of a multipart content type, as `rfc1867_post_handler()` does: a quoted
/// value runs to the closing quote, any other one to the next `,` or `;`.
fn boundary(content_type: &str) -> Result<&str, &'static str> {
    let value = content_type
        .to_ascii_lowercase()
        .find("boundary")
        .and_then(|at| content_type[at..].split_once('='))
        .map(|(_, value)| value)
        .ok_or("Missing boundary in multipart/form-data POST data")?;
    match value.strip_prefix('"') {
        Some(quoted) => quoted
            .split_once('"')
            .map(|(boundary, _)| boundary)
            .ok_or("Invalid boundary in multipart/form-data POST data"),
        None => Ok(value.split([',', ';']).next().unwrap_or(value)),
    }
}

/// Parses one part (its header block + body) into a `Part`, unless it has no `Content-Disposition`.
fn parse_part(seg: &[u8]) -> Option<Part<'_>> {
    let split = find(seg, b"\r\n\r\n")?;
    if split > MAX_PART_HEADER_BYTES {
        return None;
    }
    let header_bytes = &seg[..split];
    let content = &seg[split + 4..];
    let headers = String::from_utf8_lossy(header_bytes);
    let mut disposition: Option<(Option<String>, Option<String>)> = None;
    let mut content_type = String::new();
    for line in headers.split("\r\n") {
        let lower = line.to_ascii_lowercase();
        if lower.starts_with("content-disposition:") {
            disposition = Some((extract_quoted(line, "name"), extract_quoted(line, "filename")));
        } else if lower.starts_with("content-type:") {
            content_type = line[line.find(':').map(|i| i + 1).unwrap_or(0)..].trim().to_string();
        }
    }
    let (name, filename) = disposition?;
    Some(Part {
        name,
        filename,
        content_type,
        content,
    })
}

/// Extracts a `key=value` attribute from a `Content-Disposition` line using
/// php-src's `php_ap_getword_conf` rules: parameters are separated by `;`
/// outside quoted values, a value may be double-quoted, single-quoted, or
/// unquoted, and `\\` / `\<quote>` are unescaped inside quotes.
///
/// This is shared by the request parser and the upload-progress tracker so a
/// filename cannot mean different things to `$_FILES` and to the progress
/// snapshot written into the session file.
pub(crate) fn extract_quoted(line: &str, key: &str) -> Option<String> {
    let body = line.split_once(':').map(|(_, rest)| rest).unwrap_or(line);
    for segment in split_quoted(body, ';') {
        let Some((name, value)) = segment.split_once('=') else {
            continue;
        };
        if name.trim().eq_ignore_ascii_case(key) {
            return parse_attribute_value(value);
        }
    }
    None
}

/// Splits `data` on `delimiter` only outside single- or double-quoted runs, so
/// a `;` or `filename=` inside a quoted parameter value stays part of it.
fn split_quoted(data: &str, delimiter: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut quote: Option<char> = None;
    let mut chars = data.char_indices();
    while let Some((index, ch)) = chars.next() {
        match quote {
            Some(active) => {
                if ch == '\\' {
                    let _ = chars.next();
                } else if ch == active {
                    quote = None;
                }
            }
            None => {
                if ch == '"' || ch == '\'' {
                    quote = Some(ch);
                } else if ch == delimiter {
                    parts.push(&data[start..index]);
                    start = index + ch.len_utf8();
                }
            }
        }
    }
    parts.push(&data[start..]);
    parts
}

/// Decodes one attribute value: trims leading spaces, unquotes it with PHP's
/// `\\` / `\<quote>` rules, or takes the first whitespace-delimited token when
/// it is not quoted.
fn parse_attribute_value(raw: &str) -> Option<String> {
    let value = raw.trim_start_matches(|c| c == ' ' || c == '\t');
    let first = value.chars().next()?;
    if first != '"' && first != '\'' {
        return Some(
            value
                .split_whitespace()
                .next()
                .unwrap_or("")
                .to_string(),
        );
    }
    let mut out = String::new();
    let mut chars = value[first.len_utf8()..].chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == first {
            return Some(out);
        }
        if ch == '\\' {
            if let Some(&next) = chars.peek() {
                if next == '\\' || next == first {
                    out.push(next);
                    chars.next();
                    continue;
                }
            }
        }
        out.push(ch);
    }
    // A quoted value without a closing quote is malformed.
    None
}

/// Returns the byte offset of the first occurrence of `needle` in `haystack`.
fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return None;
    }
    memchr::memmem::find(haystack, needle)
}

/// Removes a leading `prefix` from `data` if present.
fn strip_prefix<'a>(data: &'a [u8], prefix: &[u8]) -> &'a [u8] {
    data.strip_prefix(prefix).unwrap_or(data)
}

/// Removes a trailing `suffix` from `data` if present.
fn strip_suffix<'a>(data: &'a [u8], suffix: &[u8]) -> &'a [u8] {
    data.strip_suffix(suffix).unwrap_or(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verifies a text field + a file upload parse into the expected parts.
    #[test]
    fn parses_field_and_file() {
        let ct = "multipart/form-data; boundary=X";
        let body = b"--X\r\nContent-Disposition: form-data; name=\"a\"\r\n\r\nhello\r\n--X\r\nContent-Disposition: form-data; name=\"f\"; filename=\"x.txt\"\r\nContent-Type: text/plain\r\n\r\nFILEDATA\r\n--X--\r\n";
        let parts = parse(body, ct, usize::MAX).parts;
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].name.as_deref().unwrap(), "a");
        assert!(parts[0].filename.is_none());
        assert_eq!(parts[0].content, b"hello");
        assert_eq!(parts[1].name.as_deref().unwrap(), "f");
        assert_eq!(parts[1].filename.as_deref(), Some("x.txt"));
        assert_eq!(parts[1].content_type, "text/plain");
        assert_eq!(parts[1].content, b"FILEDATA");
    }

    /// The boundary follows php's rules, quoted or not, and its absence is php's message.
    #[test]
    fn boundary_follows_php() {
        assert_eq!(boundary("multipart/form-data; boundary=a b,c"), Ok("a b"));
        assert_eq!(boundary("multipart/form-data; Boundary=\"a;b\"; x"), Ok("a;b"));
        assert_eq!(boundary("multipart/form-data"), Err("Missing boundary in multipart/form-data POST data"));
        assert_eq!(boundary("multipart/form-data; boundary"), Err("Missing boundary in multipart/form-data POST data"));
        assert_eq!(boundary("multipart/form-data; boundary=\"a"), Err("Invalid boundary in multipart/form-data POST data"));
    }

    /// Verifies a non-multipart content type yields no parts.
    #[test]
    fn non_multipart_is_empty() {
        assert!(parse(b"x=1", "application/x-www-form-urlencoded", usize::MAX)
            .parts
            .is_empty());
    }

    /// The scan stops after `max_parts` parts and reports the cut; an exact fit is not a cut.
    #[test]
    fn part_count_is_bounded() {
        let ct = "multipart/form-data; boundary=X";
        let mut body = String::new();
        for i in 0..100_000 {
            body.push_str(&format!("--X\r\nContent-Disposition: form-data; name=\"e{i}\"; filename=\"\"\r\n\r\n\r\n"));
        }
        body.push_str("--X--\r\n");
        let scan = parse(body.as_bytes(), ct, 1020);
        assert_eq!(scan.parts.len(), 1020);
        assert!(scan.truncated);
        let exact = parse(body.as_bytes(), ct, 100_000);
        assert_eq!(exact.parts.len(), 100_000);
        assert!(!exact.truncated);
    }

    /// A part whose header block is over the cap is skipped, not interpreted.
    #[test]
    fn oversized_part_header_is_skipped() {
        let ct = "multipart/form-data; boundary=X";
        let long = "a".repeat(MAX_PART_HEADER_BYTES + 1);
        let body = format!(
            "--X\r\nContent-Disposition: form-data; name=\"a\"\r\nX-Pad: {long}\r\n\r\nv\r\n--X\r\nContent-Disposition: form-data; name=\"b\"\r\n\r\nw\r\n--X--\r\n"
        );
        let parts = parse(body.as_bytes(), ct, usize::MAX).parts;
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].name.as_deref().unwrap(), "b");
    }

    /// Matches php-src's `php_ap_getword_conf`: quoted values unescape `\\` and
    /// `\<quote>`, unquoted values run to the next `;`, parameters are split
    /// only outside quotes, and `filename=` inside a quoted name is not an
    /// attribute.
    #[test]
    fn parses_escaped_and_unquoted_attribute_values() {
        let ct = "multipart/form-data; boundary=X";
        let body = b"--X\r\nContent-Disposition: form-data; name=\"f\"; filename=\"a\\\"b\\\\c.txt\"\r\n\r\nDATA\r\n--X\r\nContent-Disposition: form-data; filename=x.txt; name=f2\r\n\r\nDATA2\r\n--X\r\nContent-Disposition: form-data; name=\"description filename=notes\"\r\n\r\nTEXT\r\n--X\r\nContent-Disposition: form-data; name=\"a; filename=b\"\r\n\r\nTEXT2\r\n--X--\r\n";
        let parts = parse(body, ct, usize::MAX).parts;
        assert_eq!(parts.len(), 4);
        assert_eq!(parts[0].name.as_deref().unwrap(), "f");
        assert_eq!(
            parts[0].filename.as_deref(),
            Some("a\"b\\c.txt"),
            "escaped quote and backslash must be unescaped"
        );
        assert_eq!(parts[1].name.as_deref().unwrap(), "f2", "name= must not match inside filename=");
        assert_eq!(parts[1].filename.as_deref(), Some("x.txt"));
        assert_eq!(parts[2].name.as_deref().unwrap(), "description filename=notes");
        assert_eq!(
            parts[2].filename, None,
            "filename= inside a quoted name is not an attribute"
        );
        assert_eq!(parts[3].name.as_deref().unwrap(), "a; filename=b");
        assert_eq!(
            parts[3].filename, None,
            "a semicolon inside a quoted name is not a separator"
        );
    }

    /// Guards against reintroducing the adversarial `O(body × boundary)` scan
    /// while functional multipart fixtures continue to pin parser semantics.
    #[test]
    fn multipart_boundary_search_uses_a_linear_time_primitive() {
        let source = include_str!("multipart.rs");
        let forbidden = ["&haystack[i..i + ", "needle.len()] == needle"].concat();
        assert!(
            !source.contains(&forbidden),
            "multipart boundary search must use a linear-time byte-search primitive"
        );
    }
}

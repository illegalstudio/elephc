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
//! - The body is treated as raw bytes (file uploads are binary). Part headers are
//!   read as bytes too: field and file names keep every byte, as in php. Part
//!   contents are borrowed from the body, never copied.
//! - The boundary comes from the `Content-Type: multipart/form-data; boundary=…`
//!   header. A part with a `filename` is a file upload; otherwise it is a field.
//! - The scan is bounded: it stops after `max_parts` parts (php's
//!   `max_multipart_body_parts`), and a part whose header block exceeds
//!   [`MAX_PART_HEADER_BYTES`] is skipped without being interpreted, so a hostile
//!   body costs time proportional to the bound, not to its size.

use elephc_memory_contract::Charge;
/// Largest part header block, in bytes, that is interpreted. A part with a longer
/// block is counted but skipped: real clients send a few hundred bytes.
pub(crate) const MAX_PART_HEADER_BYTES: usize = 16 * 1024;

/// One parsed multipart part, borrowing its content from the request body.
pub(crate) struct Part<'a> {
    /// The `name="…"` from Content-Disposition, if present.
    pub name: Option<Vec<u8>>,
    /// The `filename="…"` from Content-Disposition, if present (file upload).
    pub filename: Option<Vec<u8>>,
    /// The part's `Content-Type`, or empty.
    pub content_type: Vec<u8>,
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
    /// What `parts` counts against `memory_limit` while the scan lives.
    _charge: Option<Charge>,
}

/// Scans `body` as `multipart/form-data` using the boundary in `content_type`,
/// looking at no more than `max_parts` parts (malformed ones included). Returns
/// an empty scan if the content type is not multipart or has no boundary.
pub(crate) fn parse<'a>(body: &'a [u8], content_type: &str, max_parts: usize) -> Scan<'a> {
    let mut scan = Scan {
        parts: Vec::new(),
        truncated: false,
        error: None,
        _charge: Charge::new(0),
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
        // Any slots the list has to grow by are charged before they are made.
        let capacity = scan.parts.capacity();
        let slots = if scan.parts.len() == capacity { capacity.max(4) } else { 0 };
        let grown = slots.saturating_mul(std::mem::size_of::<Part>());
        if !scan._charge.as_mut().is_some_and(|charge| charge.grow(grown)) {
            break;
        }
        scan.parts.reserve_exact(slots);
        // So are the copies of the names the headers hold, unless the block is too long to be
        // read. A part that turns out not to be one gives that charge back.
        let headers = memchr::memmem::find(seg, b"\r\n\r\n").unwrap_or(seg.len());
        let headers = if headers > MAX_PART_HEADER_BYTES { 0 } else { headers };
        let Some(parsing) = Charge::new(headers) else {
            break;
        };
        let part = parse_part(seg);
        drop(parsing);
        if let Some(part) = part {
            if !scan._charge.as_mut().is_some_and(|charge| charge.grow(headers)) {
                break;
            }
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
    let mut disposition: Option<(Option<Vec<u8>>, Option<Vec<u8>>)> = None;
    let mut content_type = Vec::new();
    for line in header_lines(header_bytes) {
        let lower = line.to_ascii_lowercase();
        if lower.starts_with(b"content-disposition:") {
            disposition = Some((extract_quoted(line, "name"), extract_quoted(line, "filename")));
        } else if lower.starts_with(b"content-type:") {
            content_type = line[b"content-type:".len()..].trim_ascii().to_vec();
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
pub(crate) fn extract_quoted(line: &[u8], key: &str) -> Option<Vec<u8>> {
    let body = line.iter().position(|&byte| byte == b':').map_or(line, |colon| &line[colon + 1..]);
    for segment in split_quoted(body, b';') {
        let Some(equals) = segment.iter().position(|&byte| byte == b'=') else {
            continue;
        };
        if segment[..equals].trim_ascii().eq_ignore_ascii_case(key.as_bytes()) {
            return parse_attribute_value(&segment[equals + 1..]);
        }
    }
    None
}

/// Splits a part's header block on CRLF.
pub(crate) fn header_lines(headers: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut rest = Some(headers);
    std::iter::from_fn(move || {
        let block = rest?;
        match memchr::memmem::find(block, b"\r\n") {
            Some(at) => {
                rest = Some(&block[at + 2..]);
                Some(&block[..at])
            }
            None => {
                rest = None;
                Some(block)
            }
        }
    })
}

/// Splits `data` on `delimiter` only outside single- or double-quoted runs, so
/// a `;` or `filename=` inside a quoted parameter value stays part of it.
fn split_quoted(data: &[u8], delimiter: u8) -> Vec<&[u8]> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut quote: Option<u8> = None;
    let mut bytes = data.iter().copied().enumerate();
    while let Some((index, byte)) = bytes.next() {
        match quote {
            Some(active) => {
                if byte == b'\\' {
                    let _ = bytes.next();
                } else if byte == active {
                    quote = None;
                }
            }
            None => {
                if byte == b'"' || byte == b'\'' {
                    quote = Some(byte);
                } else if byte == delimiter {
                    parts.push(&data[start..index]);
                    start = index + 1;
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
fn parse_attribute_value(raw: &[u8]) -> Option<Vec<u8>> {
    let start = raw.iter().position(|&byte| byte != b' ' && byte != b'\t')?;
    let value = &raw[start..];
    let first = value[0];
    if first != b'"' && first != b'\'' {
        let token = value.split(u8::is_ascii_whitespace).find(|token| !token.is_empty());
        return Some(token.unwrap_or_default().to_vec());
    }
    let mut out = Vec::new();
    let mut bytes = value[1..].iter().copied().peekable();
    while let Some(byte) = bytes.next() {
        if byte == first {
            return Some(out);
        }
        if byte == b'\\' {
            if let Some(&next) = bytes.peek() {
                if next == b'\\' || next == first {
                    out.push(next);
                    bytes.next();
                    continue;
                }
            }
        }
        out.push(byte);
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

    /// A part that is skipped, for a header block too long to read or one naming no
    /// disposition, leaves nothing charged for its headers.
    #[test]
    fn skipped_parts_keep_no_header_charge() {
        use elephc_memory_contract::fake;
        fake::reset();
        let ct = "multipart/form-data; boundary=X";
        let long = "x".repeat(MAX_PART_HEADER_BYTES + 1);
        let other = "y".repeat(1000);
        let body = format!(
            "--X\r\nX-Long: {long}\r\n\r\nv\r\n--X\r\nX-Other: {other}\r\n\r\nv\r\n--X--\r\n"
        );
        fake::set_limit(2000);
        let scan = parse(body.as_bytes(), ct, usize::MAX);
        assert!(scan.parts.is_empty());
        assert_eq!(fake::refused(), 0);
        assert_eq!(fake::live(), (scan.parts.capacity() * std::mem::size_of::<Part>()) as u64);
        drop(scan);
        assert_eq!(fake::live(), 0);
        fake::reset();
    }

    /// The charge covers every slot the part list has allocated, spare ones included.
    #[test]
    fn spare_part_slots_are_charged() {
        use elephc_memory_contract::fake;
        fake::reset();
        let ct = "multipart/form-data; boundary=X";
        let body = "--X\r\nContent-Disposition: form-data; name=\"a\"\r\n\r\nv\r\n".repeat(1000) + "--X--\r\n";
        let scan = parse(body.as_bytes(), ct, usize::MAX);
        assert_eq!(scan.parts.len(), 1000);
        let slots = scan.parts.capacity() * std::mem::size_of::<Part>();
        assert!(fake::live() >= slots as u64, "{} {slots}", fake::live());
        drop(scan);
        assert_eq!(fake::live(), 0);
        fake::reset();
    }

    /// Verifies a text field + a file upload parse into the expected parts.
    #[test]
    fn parses_field_and_file() {
        let ct = "multipart/form-data; boundary=X";
        let body = b"--X\r\nContent-Disposition: form-data; name=\"a\"\r\n\r\nhello\r\n--X\r\nContent-Disposition: form-data; name=\"f\"; filename=\"x.txt\"\r\nContent-Type: text/plain\r\n\r\nFILEDATA\r\n--X--\r\n";
        let parts = parse(body, ct, usize::MAX).parts;
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].name.as_deref().unwrap(), "a".as_bytes());
        assert!(parts[0].filename.is_none());
        assert_eq!(parts[0].content, b"hello");
        assert_eq!(parts[1].name.as_deref().unwrap(), "f".as_bytes());
        assert_eq!(parts[1].filename.as_deref(), Some("x.txt".as_bytes()));
        assert_eq!(parts[1].content_type, b"text/plain");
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
        assert_eq!(parts[0].name.as_deref().unwrap(), "b".as_bytes());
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
        assert_eq!(parts[0].name.as_deref().unwrap(), "f".as_bytes());
        assert_eq!(
            parts[0].filename.as_deref(),
            Some("a\"b\\c.txt".as_bytes()),
            "escaped quote and backslash must be unescaped"
        );
        assert_eq!(parts[1].name.as_deref().unwrap(), "f2".as_bytes(), "name= must not match inside filename=");
        assert_eq!(parts[1].filename.as_deref(), Some("x.txt".as_bytes()));
        assert_eq!(parts[2].name.as_deref().unwrap(), "description filename=notes".as_bytes());
        assert_eq!(
            parts[2].filename, None,
            "filename= inside a quoted name is not an attribute"
        );
        assert_eq!(parts[3].name.as_deref().unwrap(), "a; filename=b".as_bytes());
        assert_eq!(
            parts[3].filename, None,
            "a semicolon inside a quoted name is not a separator"
        );
    }

    /// Names that are not UTF-8 keep their bytes and stay distinct.
    #[test]
    fn names_keep_every_byte() {
        let ct = "multipart/form-data; boundary=X";
        let body = b"--X\r\nContent-Disposition: form-data; name=\"a\xff\"; filename=\"\xfe.txt\"\r\n\r\nv\r\n--X\r\nContent-Disposition: form-data; name=a\xfe\r\n\r\nw\r\n--X--\r\n";
        let parts = parse(body, ct, usize::MAX).parts;
        assert_eq!(parts[0].name.as_deref().unwrap(), b"a\xff");
        assert_eq!(parts[0].filename.as_deref().unwrap(), b"\xfe.txt");
        assert_eq!(parts[1].name.as_deref().unwrap(), b"a\xfe");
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

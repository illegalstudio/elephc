//! Purpose:
//! A minimal cleartext HTTP/2 server that answers one request with one `PUSH_PROMISE`, so the
//! `CURLMOPT_PUSHFUNCTION` path runs in CI without an external service.
//!
//! Called from:
//! - `tests/codegen/curl/multi.rs`'s push fixtures.
//!
//! Key details:
//! - Prior-knowledge HTTP/2 (`CURL_HTTP_VERSION_2_PRIOR_KNOWLEDGE`) avoids a TLS fixture:
//!   the server reads the client preface, sends an empty SETTINGS frame, then serves the
//!   parent stream and one promised stream with the static HPACK entries.
//! - The HPACK block is deliberately literal/static-table only: `:method GET`, `:scheme
//!   http`, `:authority`, `:path /pushed`, and `:status 200`. No dynamic table, no Huffman,
//!   no continuation frames, so a codegen fixture needs no HTTP/2 crate.
//! - The parent response is written immediately after the push promise; the promised stream
//!   follows. A denying callback sends `RST_STREAM`, which this server ignores because the
//!   bytes are already queued.
//! - One listener serves one connection per accepted socket, with a read timeout, so a
//!   failing transfer cannot hang the test process.

use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::time::Duration;

/// A running cleartext HTTP/2 push server plus the port it bound.
pub(crate) struct LocalH2PushServer {
    port: u16,
}

impl LocalH2PushServer {
    /// Binds `127.0.0.1:0` and serves one HTTP/2 push connection at a time.
    pub(crate) fn spawn() -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("curl h2 fixture: bind port");
        let port = listener
            .local_addr()
            .expect("curl h2 fixture: local addr")
            .port();
        std::thread::spawn(move || loop {
            match listener.accept() {
                Ok((sock, _)) => serve_one(sock, port),
                Err(_) => return,
            }
        });
        Self { port }
    }

    /// Builds `http://127.0.0.1:<port><path>` for this server.
    pub(crate) fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{}", self.port, path)
    }
}

/// Serves one prior-knowledge HTTP/2 connection: request headers, push promise, two bodies.
fn serve_one(mut sock: TcpStream, port: u16) {
    let _ = sock.set_read_timeout(Some(Duration::from_secs(5)));
    let mut preface = [0u8; 24];
    if sock.read_exact(&mut preface).is_err() || &preface != b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n" {
        return;
    }
    // An empty server SETTINGS frame is enough for libcurl to start the request.
    if write_frame(&mut sock, 0, FRAME_SETTINGS, 0, &[]).is_err() {
        return;
    }

    let mut saw_request = false;
    let mut push_enabled = true;
    loop {
        let Some((length, frame_type, flags, stream_id)) = read_frame_header(&mut sock) else {
            break;
        };
        let mut payload = vec![0u8; length];
        if sock.read_exact(&mut payload).is_err() {
            break;
        }
        match frame_type {
            FRAME_SETTINGS if flags & FLAG_ACK == 0 => {
                for setting in payload.chunks_exact(6) {
                    let id = u16::from_be_bytes([setting[0], setting[1]]);
                    if id == SETTINGS_ENABLE_PUSH {
                        push_enabled = u32::from_be_bytes([
                            setting[2], setting[3], setting[4], setting[5],
                        ]) != 0;
                    }
                }
                let _ = write_frame(&mut sock, 0, FRAME_SETTINGS, FLAG_ACK, &[]);
            }
            FRAME_HEADERS if stream_id == 1 => {
                saw_request = true;
                break;
            }
            FRAME_PING if flags & FLAG_ACK == 0 => {
                let _ = write_frame(&mut sock, 0, FRAME_PING, FLAG_ACK, &payload);
            }
            _ => {}
        }
    }
    if !saw_request {
        let _ = sock.shutdown(Shutdown::Both);
        return;
    }

    let authority = format!("127.0.0.1:{port}");
    if push_enabled {
        let mut promised = Vec::new();
        promised.extend_from_slice(&2u32.to_be_bytes());
        promised.push(0x82); // :method GET (static index 2)
        promised.push(0x86); // :scheme http (static index 6)
        promised.push(0x01); // :authority (static index 1, literal value)
        encode_hpack_string(&mut promised, authority.as_bytes());
        promised.push(0x04); // :path (static index 4, literal value)
        encode_hpack_string(&mut promised, b"/pushed");
        let _ = write_frame(
            &mut sock,
            1,
            FRAME_PUSH_PROMISE,
            FLAG_END_HEADERS,
            &promised,
        );
    }

    // The parent response, then the promised response. `:status 200` is static index 8.
    let _ = write_frame(&mut sock, 1, FRAME_HEADERS, FLAG_END_HEADERS, &[0x88]);
    let _ = write_frame(
        &mut sock,
        1,
        FRAME_DATA,
        FLAG_END_STREAM,
        b"main response",
    );
    if push_enabled {
        let _ = write_frame(&mut sock, 2, FRAME_HEADERS, FLAG_END_HEADERS, &[0x88]);
        let _ = write_frame(
            &mut sock,
            2,
            FRAME_DATA,
            FLAG_END_STREAM,
            b"pushed response",
        );
    }

    // Drain whatever the client sends (WINDOW_UPDATE, RST_STREAM on denial, SETTINGS ACKs)
    // until it closes or the read timeout fires, then close our side.
    let mut scratch = [0u8; 1024];
    while let Ok(read) = sock.read(&mut scratch) {
        if read == 0 {
            break;
        }
    }
    let _ = sock.shutdown(Shutdown::Both);
}

/// HTTP/2 frame type: DATA.
const FRAME_DATA: u8 = 0;
/// HTTP/2 frame type: HEADERS.
const FRAME_HEADERS: u8 = 1;
/// HTTP/2 frame type: SETTINGS.
const FRAME_SETTINGS: u8 = 4;
/// HTTP/2 frame type: PUSH_PROMISE.
const FRAME_PUSH_PROMISE: u8 = 5;
/// HTTP/2 frame type: PING.
const FRAME_PING: u8 = 6;
/// Setting/flag: END_STREAM.
const FLAG_END_STREAM: u8 = 0x1;
/// Setting/flag: ACK.
const FLAG_ACK: u8 = 0x1;
/// Setting/flag: END_HEADERS.
const FLAG_END_HEADERS: u8 = 0x4;
/// SETTINGS_ENABLE_PUSH (RFC 9113 §6.5.2).
const SETTINGS_ENABLE_PUSH: u16 = 2;

/// Reads a 9-byte HTTP/2 frame header and returns `(length, type, flags, stream_id)`.
fn read_frame_header(sock: &mut TcpStream) -> Option<(usize, u8, u8, u32)> {
    let mut header = [0u8; 9];
    sock.read_exact(&mut header).ok()?;
    let length = ((header[0] as usize) << 16) | ((header[1] as usize) << 8) | header[2] as usize;
    let frame_type = header[3];
    let flags = header[4];
    let stream_id = u32::from_be_bytes([header[5] & 0x7f, header[6], header[7], header[8]]);
    Some((length, frame_type, flags, stream_id))
}

/// Writes one HTTP/2 frame with the standard 9-byte header.
fn write_frame(
    sock: &mut TcpStream,
    stream_id: u32,
    frame_type: u8,
    flags: u8,
    payload: &[u8],
) -> std::io::Result<()> {
    let length = payload.len();
    let mut header = [0u8; 9];
    header[0] = ((length >> 16) & 0xff) as u8;
    header[1] = ((length >> 8) & 0xff) as u8;
    header[2] = (length & 0xff) as u8;
    header[3] = frame_type;
    header[4] = flags;
    header[5..9].copy_from_slice(&stream_id.to_be_bytes());
    sock.write_all(&header)?;
    sock.write_all(payload)?;
    sock.flush()
}

/// Appends one non-Huffman HPACK string: a 7-bit length prefix and the raw bytes.
fn encode_hpack_string(out: &mut Vec<u8>, value: &[u8]) {
    if value.len() < 127 {
        out.push(value.len() as u8);
    } else {
        out.push(0x7f);
        let mut remaining = value.len() - 127;
        while remaining >= 128 {
            out.push(((remaining & 0x7f) as u8) | 0x80);
            remaining >>= 7;
        }
        out.push(remaining as u8);
    }
    out.extend_from_slice(value);
}

//! Compression for the phone's link: deflated event socket frames, gzipped opt-in JSON RPC
//! answers, and RFC 9110 `Accept-Encoding` gzip compression for Live page HTML responses.
//!
//! CDXC:StateSync 2026-11-12 DECISION:
//! The user chose compression the phone can undo in JavaScript, so it ships over the air, negotiated so nothing changes for older phones or computers ("New behaviour only when both sides announce a capability"); SSH-level compression needs native builds and is only proposed. Nothing on the phone's link was compressed: on a test computer the sessions list compressed 13.6x, a working agent's chat stream 3.5x and the 79 KiB model catalog 7x. `ghostex server endpoint` lists `linkCompression`, and only a client that saw it asks:
//! - An `/api/events` socket opened with `encoding=deflate` gets every frame as a binary message: the frame's text through one raw deflate stream per socket, flushed after each frame (permessage-deflate's framing, kept in the app so iOS needs no WebSocket extension). The phone inflates it with its own window (apps/mobile/app/src/remote/inflate.ts).
//! - An HTTP request with [`COMPRESS_HEADER`]`: gzip` and `Accept-Encoding: gzip` gets a JSON answer of at least [`MIN_GZIP_BYTES`] gzipped with `Content-Encoding: gzip`, which the phone's native HTTP stacks undo before JavaScript sees it. The header keeps every client that sends `Accept-Encoding: gzip` on its own (old phones, the CLI's ureq) on today's bytes.
//! SEE-ALSO: `GXSERVER_ENDPOINT_CAPABILITY_LINK_COMPRESSION` in packages/gx-protocol/src/lib.rs, apps/mobile/app/src/chat/rust/machine-link.ts, apps/mobile/app/src/inventory/summaryStream.ts.
//!
//! CDXC:LivePages 2027-01-02 DECISION:
//! Accepted S6: Live page HTML responses (`/visual/<id>`, relayed `/linked/<sid>/visual/<id>` and
//! `/peer-page/<sid>/visual/<id>`, `/visual/<id>/export`, and shared Live page `/` / `/index.html`)
//! negotiate `gzip` via standard `Accept-Encoding` so phones' WebViews (iOS WKWebView and Android
//! WebView, including installed apps with no update) and browsers receive compressed HTML (~580 KB
//! raw -> ~178 KB gzip) while binary assets, ranged/partial responses, and clients that omit or
//! exclude gzip (`q=0`, unsupported codings, explicit `identity` preference) stay uncompressed.

use std::io::Write;

use axum::body::Body;
use axum::http::{header, HeaderMap, HeaderValue, Method, Response, StatusCode};
use flate2::write::{DeflateEncoder, GzEncoder};
use flate2::Compression;

/// The request header a client sends to ask for gzipped JSON RPC answers (with `Accept-Encoding: gzip`).
pub(crate) const COMPRESS_HEADER: &str = "x-gxserver-compress";
/// Smaller answers are sent as they are: gzip's header and the work cost more than they save.
pub(crate) const MIN_GZIP_BYTES: usize = 1024;
/// Larger answers (a big image or film-embedded export) are sent as they are rather than held in memory twice.
pub(crate) const MAX_GZIP_BYTES: usize = 32 * 1024 * 1024;

/// One socket's deflate stream: each frame comes out as the bytes that decode to exactly it, given the
/// frames before it.
pub(crate) struct FrameDeflater {
    encoder: DeflateEncoder<Vec<u8>>,
}

impl FrameDeflater {
    pub(crate) fn new() -> Self {
        Self {
            // CDXC:StateSync 2026-12-28 WHY:
            // Level 6 (`Compression::default()`) burned significant CPU compressing high-rate WS
            // JSON frames across 60+ active chats. Level 1 (`Compression::fast()`) keeps the exact
            // same RFC 1951 / RFC 7692 raw deflate + sync-flush wire format (100% compatible with
            // v11.2.1+ phones and desktop) while sharply cutting per-frame compression CPU.
            encoder: DeflateEncoder::new(Vec::new(), Compression::fast()),
        }
    }

    /// The deflated bytes of `text`, ending at a sync flush (`00 00 ff ff`), so the receiver can inflate it
    /// now. None only if the in-memory encoder failed, which leaves the stream unusable.
    pub(crate) fn frame(&mut self, text: &str) -> Option<Vec<u8>> {
        self.encoder.write_all(text.as_bytes()).ok()?;
        self.encoder.flush().ok()?;
        Some(std::mem::take(self.encoder.get_mut()))
    }
}

fn header_has(headers: &HeaderMap, name: impl header::AsHeaderName, token: &str) -> bool {
    headers
        .get_all(name)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .any(|part| {
            part.split(';')
                .next()
                .is_some_and(|coding| coding.trim().eq_ignore_ascii_case(token))
        })
}

/// Parses an RFC 9110 §12.4.2 `qvalue` (`0`..=`1` with at most 3 decimal digits) into milles (`0..=1000`).
fn parse_qvalue(raw: &str) -> Option<u16> {
    let raw = raw.trim();
    if raw == "1" {
        return Some(1000);
    }
    if let Some(frac) = raw.strip_prefix("1.") {
        return (frac.len() <= 3 && frac.bytes().all(|b| b == b'0')).then_some(1000);
    }
    if raw == "0" {
        return Some(0);
    }
    if let Some(frac) = raw.strip_prefix("0.") {
        if frac.len() > 3 || !frac.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let mut value = 0_u16;
        let mut place = 100_u16;
        for b in frac.bytes() {
            value += u16::from(b - b'0') * place;
            place /= 10;
        }
        return Some(value);
    }
    None
}

/// Whether `headers`'s `Accept-Encoding` negotiates `gzip` per RFC 9110 §12.5.3:
/// - Absent or empty `Accept-Encoding` falls back to uncompressed (`false`).
/// - Recognizes `gzip`, `x-gzip` (case-insensitive), `identity`, and `*`.
/// - Respects explicit exclusions (`gzip;q=0`, `x-gzip;q=0`, `*;q=0`) even when `*` is present.
/// - Respects explicit `identity` preference (`identity;q=1, gzip;q=0.5` -> `false`).
/// - Ignores unsupported codings (`br`, `deflate`, `zstd`, ...) and malformed `q` parameters.
pub(crate) fn accepts_gzip(headers: &HeaderMap) -> bool {
    let mut saw_header = false;
    let mut gzip_excluded = false;
    let mut gzip_q: Option<u16> = None;
    let mut identity_excluded = false;
    let mut identity_q: Option<u16> = None;
    let mut wildcard_q: Option<u16> = None;

    for header_value in headers.get_all(header::ACCEPT_ENCODING) {
        saw_header = true;
        let Ok(text) = header_value.to_str() else {
            continue;
        };
        for item in text.split(',') {
            let item = item.trim();
            if item.is_empty() {
                continue;
            }
            let mut parts = item.split(';');
            let coding = parts.next().unwrap_or_default().trim();
            if coding.is_empty() {
                continue;
            }
            let mut q: Option<u16> = None;
            let mut malformed = false;
            for param in parts {
                let param = param.trim();
                if param.is_empty() {
                    continue;
                }
                let Some((name, value)) = param.split_once('=') else {
                    malformed = true;
                    break;
                };
                if name.trim().eq_ignore_ascii_case("q") {
                    if q.is_some() {
                        malformed = true;
                        break;
                    }
                    match parse_qvalue(value) {
                        Some(parsed) => q = Some(parsed),
                        None => {
                            malformed = true;
                            break;
                        }
                    }
                }
            }
            if malformed {
                continue;
            }
            let q = q.unwrap_or(1000);
            if coding.eq_ignore_ascii_case("gzip") || coding.eq_ignore_ascii_case("x-gzip") {
                if q == 0 {
                    gzip_excluded = true;
                } else {
                    gzip_q = Some(gzip_q.map_or(q, |prev| prev.max(q)));
                }
            } else if coding.eq_ignore_ascii_case("identity") {
                if q == 0 {
                    identity_excluded = true;
                } else {
                    identity_q = Some(identity_q.map_or(q, |prev| prev.max(q)));
                }
            } else if coding == "*" {
                wildcard_q = Some(wildcard_q.map_or(q, |prev| prev.min(q)));
            }
        }
    }

    if !saw_header || gzip_excluded {
        return false;
    }
    let effective_gzip_q = gzip_q.or(wildcard_q).unwrap_or(0);
    if effective_gzip_q == 0 {
        return false;
    }
    if !identity_excluded && identity_q.is_some_and(|iq| iq > effective_gzip_q) {
        return false;
    }
    true
}

/// Whether this HTTP request is eligible for `gzip` content-coding negotiation (never `HEAD` or
/// `Range` requests, which must preserve uncompressed byte offsets and empty `HEAD` bodies).
pub(crate) fn request_allows_compression(method: &Method, request: &HeaderMap) -> bool {
    *method != Method::HEAD && !request.contains_key(header::RANGE) && accepts_gzip(request)
}

/// Whether the request asked for gzipped JSON RPC answers the Ghostex way.
pub(crate) fn wants_gzip(request: &HeaderMap) -> bool {
    header_has(request, COMPRESS_HEADER, "gzip") && accepts_gzip(request)
}

/// Gzip-encodes `bytes` when its length falls in `[MIN_GZIP_BYTES, MAX_GZIP_BYTES]` and encoding
/// actually reduces size. Returns `None` if ineligible, failed, or not smaller than input.
pub(crate) fn encode_gzip(bytes: &[u8]) -> Option<Vec<u8>> {
    if !(MIN_GZIP_BYTES..=MAX_GZIP_BYTES).contains(&bytes.len()) {
        return None;
    }
    let mut encoder = GzEncoder::new(Vec::with_capacity(bytes.len() / 4), Compression::new(5));
    encoder.write_all(bytes).ok()?;
    let gzipped = encoder.finish().ok()?;
    (gzipped.len() < bytes.len()).then_some(gzipped)
}

/// Merges `Accept-Encoding` into `Vary` across all existing `Vary` header lines without duplicating
/// tokens (case-insensitive).
pub(crate) fn append_vary_accept_encoding(headers: &mut HeaderMap) {
    let mut values = Vec::new();
    for value in headers.get_all(header::VARY) {
        let Ok(text) = value.to_str() else {
            continue;
        };
        for part in text.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            if !values
                .iter()
                .any(|existing: &String| existing.eq_ignore_ascii_case(part))
            {
                values.push(part.to_string());
            }
        }
    }
    if !values
        .iter()
        .any(|existing| existing.eq_ignore_ascii_case("Accept-Encoding"))
    {
        values.push("Accept-Encoding".to_string());
    }
    if let Ok(merged) = HeaderValue::from_str(&values.join(", ")) {
        headers.insert(header::VARY, merged);
    }
}

/// Weakens a strong `ETag` (`"..."` -> `W/"..."`) when applying a content-coding transform
/// (RFC 9110 §8.8.3.3). Already-weak ETags are preserved as-is.
fn weaken_strong_etag(headers: &mut HeaderMap) {
    let Some(etag) = headers
        .get(header::ETAG)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
    else {
        return;
    };
    if etag.starts_with('"') {
        if let Ok(weak) = HeaderValue::from_str(&format!("W/{etag}")) {
            headers.insert(header::ETAG, weak);
        }
    }
}

/// Applies `Content-Encoding: gzip`, exact encoded `Content-Length`, `Vary: Accept-Encoding`, and
/// strong-ETag weakening to `headers`.
pub(crate) fn apply_gzip_headers(headers: &mut HeaderMap, encoded_len: usize) {
    headers.insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
    headers.insert(header::CONTENT_LENGTH, HeaderValue::from(encoded_len));
    weaken_strong_etag(headers);
    append_vary_accept_encoding(headers);
}

fn is_media_type(headers: &HeaderMap, expected: &str) -> bool {
    headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .is_some_and(|media| media.trim().eq_ignore_ascii_case(expected))
}

fn response_is_compressible_status(status: StatusCode) -> bool {
    !status.is_informational()
        && !status.is_redirection()
        && !matches!(
            status,
            StatusCode::NO_CONTENT | StatusCode::PARTIAL_CONTENT | StatusCode::NOT_MODIFIED
        )
}

/// Negotiates gzip compression for a `text/html` response (e.g. Live page fallback / gone HTML):
/// always adds `Vary: Accept-Encoding` on negotiable HTML responses, never double-compresses or
/// touches non-HTML / partial / conditional / `HEAD` / `Range` responses, and falls back to
/// uncompressed bytes when gzip is not negotiated, out of size bounds, or does not save bytes.
pub(crate) async fn compress_html_response(
    method: &Method,
    request_headers: &HeaderMap,
    mut response: Response<Body>,
) -> Response<Body> {
    if !is_media_type(response.headers(), "text/html")
        || !response_is_compressible_status(response.status())
        || response.headers().contains_key(header::CONTENT_RANGE)
    {
        return response;
    }
    append_vary_accept_encoding(response.headers_mut());
    if response.headers().contains_key(header::CONTENT_ENCODING)
        || !request_allows_compression(method, request_headers)
    {
        return response;
    }
    let size = axum::body::HttpBody::size_hint(response.body()).exact();
    let Some(size) =
        size.filter(|size| (MIN_GZIP_BYTES as u64..=MAX_GZIP_BYTES as u64).contains(size))
    else {
        return response;
    };
    let (mut parts, body) = response.into_parts();
    let Ok(bytes) = axum::body::to_bytes(body, size as usize).await else {
        return Response::from_parts(parts, Body::empty());
    };
    let Some(gzipped) = encode_gzip(&bytes) else {
        parts
            .headers
            .insert(header::CONTENT_LENGTH, HeaderValue::from(bytes.len()));
        return Response::from_parts(parts, Body::from(bytes));
    };
    apply_gzip_headers(&mut parts.headers, gzipped.len());
    Response::from_parts(parts, Body::from(gzipped))
}

/// `response` gzipped when the request asked for it and the answer is JSON of a known size worth it.
pub(crate) async fn gzip_answer(wanted: bool, response: Response<Body>) -> Response<Body> {
    if !wanted
        || response.headers().contains_key(header::CONTENT_ENCODING)
        || response.headers().contains_key(header::CONTENT_RANGE)
        || !response_is_compressible_status(response.status())
    {
        return response;
    }
    let json = is_media_type(response.headers(), "application/json");
    let size = axum::body::HttpBody::size_hint(response.body()).exact();
    let Some(size) =
        size.filter(|size| json && (MIN_GZIP_BYTES as u64..=MAX_GZIP_BYTES as u64).contains(size))
    else {
        return response;
    };
    let (mut parts, body) = response.into_parts();
    let Ok(bytes) = axum::body::to_bytes(body, size as usize).await else {
        // The body could not be read again; nothing usable is left to send.
        return Response::from_parts(parts, Body::empty());
    };
    let Some(gzipped) = encode_gzip(&bytes) else {
        return Response::from_parts(parts, Body::from(bytes));
    };
    apply_gzip_headers(&mut parts.headers, gzipped.len());
    Response::from_parts(parts, Body::from(gzipped))
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::DeflateDecoder;

    const SYNC_FLUSH_TRAILER: [u8; 4] = [0x00, 0x00, 0xff, 0xff];

    fn sample_ws_frames() -> Vec<String> {
        let mut frames = Vec::with_capacity(64);
        frames.push(
            serde_json::json!({
                "type": "stateSnapshot",
                "sessions": (0..64).map(|idx| serde_json::json!({
                    "projectId": format!("P{:04}", idx / 8),
                    "sessionId": format!("G{:04x}", idx),
                    "title": format!("Session {idx} investigation"),
                    "activity": if idx % 3 == 0 { "working" } else { "idle" },
                    "lifecycleState": "running",
                    "agent": "claude",
                    "updatedAt": 1_798_416_000_000_i64 + idx as i64 * 1000,
                })).collect::<Vec<_>>(),
            })
            .to_string(),
        );
        for idx in 0..63 {
            frames.push(
                serde_json::json!({
                    "type": "sessionChatDelta",
                    "projectId": format!("P{:04}", idx / 8),
                    "sessionId": format!("G{:04x}", idx),
                    "revision": idx + 1,
                    "activity": if idx % 5 == 0 { "waiting" } else { "working" },
                    "delta": format!(
                        "Streaming assistant reply chunk #{idx}: inspecting server/src/server/link_compression.rs and verifying permessage-deflate sync-flush framing across 60+ active chats."
                    ),
                })
                .to_string(),
            );
        }
        frames
    }

    fn inflate_frames(encoded_frames: &[Vec<u8>]) -> Vec<String> {
        let mut decoder = DeflateDecoder::new(Vec::new());
        let mut decoded = Vec::with_capacity(encoded_frames.len());
        for frame in encoded_frames {
            assert!(
                frame.ends_with(&SYNC_FLUSH_TRAILER),
                "deflated frame must end with RFC 7692 sync flush trailer 00 00 ff ff"
            );
            decoder.write_all(frame).expect("inflate write");
            decoder.flush().expect("inflate flush");
            let bytes = std::mem::take(decoder.get_mut());
            decoded.push(String::from_utf8(bytes).expect("valid utf-8"));
        }
        decoded
    }

    #[test]
    fn frame_deflater_round_trips_multi_frame_stream_with_sync_flush_trailers() {
        let input = sample_ws_frames();
        let mut deflater = FrameDeflater::new();
        let encoded: Vec<Vec<u8>> = input
            .iter()
            .map(|frame| deflater.frame(frame).expect("deflate frame"))
            .collect();
        let decoded = inflate_frames(&encoded);
        assert_eq!(decoded, input);
    }

    #[test]
    fn frame_deflater_fast_stream_matches_default_level_decoded_output() {
        let input = sample_ws_frames();
        let mut fast = FrameDeflater::new();
        let mut default_encoder = DeflateEncoder::new(Vec::new(), Compression::default());
        let fast_encoded: Vec<Vec<u8>> = input
            .iter()
            .map(|frame| fast.frame(frame).expect("fast deflate"))
            .collect();
        let default_encoded: Vec<Vec<u8>> = input
            .iter()
            .map(|frame| {
                default_encoder.write_all(frame.as_bytes()).unwrap();
                default_encoder.flush().unwrap();
                std::mem::take(default_encoder.get_mut())
            })
            .collect();
        assert_eq!(inflate_frames(&fast_encoded), input);
        assert_eq!(inflate_frames(&default_encoded), input);
    }

    fn headers_with(values: &[(&str, &str)]) -> HeaderMap {
        let mut map = HeaderMap::new();
        for (name, value) in values {
            map.append(
                header::HeaderName::from_bytes(name.as_bytes()).unwrap(),
                HeaderValue::from_str(value).unwrap(),
            );
        }
        map
    }

    #[test]
    fn accepts_gzip_negotiates_rfc9110_encodings_and_exclusions() {
        // Accepted cases
        for header_val in [
            "gzip",
            "GZIP",
            "x-gzip",
            "X-GZIP",
            "gzip, deflate, br",
            "br, zstd, gzip;q=0.8",
            "gzip; q=1.000",
            "gzip;q=0.001",
            "gzip;foo=bar",
            "*",
            "br, *;q=0.5",
            "gzip;q=0.5, identity;q=0.5",
            "gzip;q=0.8, identity;q=0.5",
            "gzip;q=0.5, identity;q=0",
            "identity;q=0, *",
        ] {
            let headers = headers_with(&[("accept-encoding", header_val)]);
            assert!(
                accepts_gzip(&headers),
                "expected accepts_gzip=true for Accept-Encoding: {header_val}"
            );
        }

        // Absent / empty / unsupported / excluded / identity-preferred / malformed
        assert!(!accepts_gzip(&HeaderMap::new()));
        for header_val in [
            "",
            "   ",
            "identity",
            "br",
            "br, deflate, zstd",
            "gzip;q=0",
            "gzip; q=0.0",
            "gzip;q=0.000",
            "x-gzip;q=0",
            "gzip;q=0, *",
            "*, gzip;q=0",
            "gzip;q=0, gzip;q=1",
            "*;q=0",
            "br, *;q=0",
            "gzip;q=0.5, identity;q=1.0",
            "identity;q=0.9, gzip;q=0.4",
            "identity;q=1, *;q=0.5",
            "gzip;foo=bar;q=0",
            "gzip;q=invalid",
            "gzip;q=1.5",
            "gzip;q=0.1234",
            "gzip;q=-0.5",
            "gzip;q=0.5;q=0.5",
        ] {
            let headers = headers_with(&[("accept-encoding", header_val)]);
            assert!(
                !accepts_gzip(&headers),
                "expected accepts_gzip=false for Accept-Encoding: {header_val}"
            );
        }

        // Multiple Accept-Encoding header lines
        assert!(accepts_gzip(&headers_with(&[
            ("accept-encoding", "br"),
            ("accept-encoding", "gzip;q=0.7"),
        ])));
        assert!(!accepts_gzip(&headers_with(&[
            ("accept-encoding", "*"),
            ("accept-encoding", "gzip;q=0"),
        ])));
    }

    #[test]
    fn request_allows_compression_skips_head_and_range() {
        let gzip_headers = headers_with(&[("accept-encoding", "gzip, deflate, br")]);
        assert!(request_allows_compression(&Method::GET, &gzip_headers));
        assert!(!request_allows_compression(&Method::HEAD, &gzip_headers));

        let range_headers = headers_with(&[
            ("accept-encoding", "gzip, deflate, br"),
            ("range", "bytes=0-100"),
        ]);
        assert!(!request_allows_compression(&Method::GET, &range_headers));
    }

    #[test]
    fn wants_gzip_still_requires_opt_in_header_and_respects_q0() {
        assert!(wants_gzip(&headers_with(&[
            (COMPRESS_HEADER, "gzip"),
            ("accept-encoding", "gzip"),
        ])));
        assert!(!wants_gzip(&headers_with(&[("accept-encoding", "gzip")])));
        assert!(!wants_gzip(&headers_with(&[
            (COMPRESS_HEADER, "gzip"),
            ("accept-encoding", "gzip;q=0"),
        ])));
    }

    #[tokio::test]
    async fn compress_html_response_preserves_headers_etag_vary_and_skips_binary_or_double() {
        use flate2::read::GzDecoder;
        use std::io::Read;

        let big_html = format!(
            "<!doctype html><html><body>{}</body></html>",
            "Hello Live page! ".repeat(500)
        );

        // 1. Standard HTML with strong ETag and existing Vary: Origin -> gzipped, weakened ETag, merged Vary.
        let mut resp = Response::new(Body::from(big_html.clone()));
        resp.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/html; charset=utf-8"),
        );
        resp.headers_mut()
            .insert(header::ETAG, HeaderValue::from_static("\"abc123\""));
        resp.headers_mut()
            .insert(header::VARY, HeaderValue::from_static("Origin"));
        let req_headers = headers_with(&[("accept-encoding", "gzip, deflate")]);
        let out = compress_html_response(&Method::GET, &req_headers, resp).await;
        assert_eq!(out.headers().get(header::CONTENT_ENCODING).unwrap(), "gzip");
        assert_eq!(out.headers().get(header::ETAG).unwrap(), "W/\"abc123\"");
        assert_eq!(
            out.headers().get(header::VARY).unwrap(),
            "Origin, Accept-Encoding"
        );
        let wire = axum::body::to_bytes(out.into_body(), 1024 * 1024)
            .await
            .unwrap();
        assert!(wire.len() < big_html.len());
        let mut decoded = String::new();
        GzDecoder::new(wire.as_ref())
            .read_to_string(&mut decoded)
            .unwrap();
        assert_eq!(decoded, big_html);

        // 2. Already Content-Encoding: gzip -> never double-compressed.
        let mut pre = Response::new(Body::from(wire.clone()));
        pre.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/html; charset=utf-8"),
        );
        pre.headers_mut()
            .insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
        let out = compress_html_response(&Method::GET, &req_headers, pre).await;
        let out_bytes = axum::body::to_bytes(out.into_body(), 1024 * 1024)
            .await
            .unwrap();
        assert_eq!(out_bytes, wire);

        // 3. Binary content type (image/png) -> untouched, no Vary or Content-Encoding added.
        let mut img = Response::new(Body::from(vec![0x89; 4096]));
        img.headers_mut()
            .insert(header::CONTENT_TYPE, HeaderValue::from_static("image/png"));
        let out = compress_html_response(&Method::GET, &req_headers, img).await;
        assert!(out.headers().get(header::CONTENT_ENCODING).is_none());
        assert!(out.headers().get(header::VARY).is_none());

        // 4. 206 Partial Content / 304 Not Modified -> untouched.
        for status in [StatusCode::PARTIAL_CONTENT, StatusCode::NOT_MODIFIED] {
            let mut r = Response::new(Body::from(big_html.clone()));
            *r.status_mut() = status;
            r.headers_mut().insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("text/html; charset=utf-8"),
            );
            let out = compress_html_response(&Method::GET, &req_headers, r).await;
            assert!(out.headers().get(header::CONTENT_ENCODING).is_none());
        }

        // 5. Below MIN_GZIP_BYTES -> uncompressed, still carries Vary: Accept-Encoding.
        let mut tiny = Response::new(Body::from("<p>hi</p>"));
        tiny.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/html; charset=utf-8"),
        );
        let out = compress_html_response(&Method::GET, &req_headers, tiny).await;
        assert!(out.headers().get(header::CONTENT_ENCODING).is_none());
        assert_eq!(out.headers().get(header::VARY).unwrap(), "Accept-Encoding");
    }
}

//! Regression tests for Live page HTTP gzip compression (S6):
//! - Direct `GET /visual/<id>` (phone WebView, desktop CEF, browser, `ureq`)
//! - Connected-computer relayed path (`GET /linked/<sid>/visual/<id>` -> peer `GET /peer-page/<sid>/visual/<id>`)
//! - Exported Live page (`GET /visual/<id>/export`)
//! - Public share-proxy Live page (`ShareProxyTarget::Page`, `GET /` and `GET /index.html`)
//! - Binary subresources (`/visual/<id>/asset/<hash>`, `/visual/video/<token>/stream`, `Range`/`206`, `HEAD`)

use super::*;
use base64::Engine as _;
use flate2::read::GzDecoder;
use std::io::Read;
use std::net::SocketAddr;

/// Generates a realistic ~580 KB synthetic Live page HTML with v2 metadata, question kit cards,
/// structured report sections/tables/code blocks, and an inline PNG large enough to split under
/// `?gx-assets=1`.
fn synthetic_live_page_html() -> String {
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    png.resize(24 * 1024, 0x5a);
    let png_b64 = base64::engine::general_purpose::STANDARD.encode(&png);

    let mut html = String::with_capacity(620 * 1024);
    html.push_str(
        "<!doctype html><html lang=\"en\"><head>\
         <meta charset=\"utf-8\">\
         <meta name=\"ghostex-page\" content=\"v2\">\
         <title>Live Page Compression Benchmark Report</title>\
         <style>\
           .grid{display:grid;grid-template-columns:repeat(auto-fit,minmax(240px,1fr));gap:14px}\
           .metric{padding:12px 16px;border-radius:12px;border:1px solid rgba(128,128,128,.2)}\
           table{width:100%;border-collapse:collapse}td,th{padding:8px 10px;text-align:left}\
         </style>\
         </head><body>\
         <main><h1>Live Page Compression Verification</h1>\
         <figure><img src=\"data:image/png;base64,",
    );
    html.push_str(&png_b64);
    html.push_str("\" alt=\"Synthetic chart\"></figure>");
    html.push_str(
        "<gx-questions>\
         <gx-question tag=\"auto\" name=\"rollout\" title=\"Ship Live page gzip compression?\">\
         <gx-choice value=\"yes\">Yes, enable for direct and relayed Live pages</gx-choice>\
         <gx-choice value=\"no\">Keep uncompressed</gx-choice>\
         </gx-question></gx-questions>",
    );
    // Repeat realistic structured HTML sections until the rendered page is ~580 KB.
    for section in 0..420 {
        html.push_str(&format!(
            "<section class=\"card\" id=\"sec-{section}\">\
             <h2>Section {section}: Phone transfer analysis &amp; cache behaviour</h2>\
             <p>Measured latency and encoded payload for mobile WebView navigation #{section} \
             over SSH and Easy Connect forwards with standard Accept-Encoding negotiation, \
             preserving CSP sandbox headers, Vary cache keys, and uncompressed fallbacks.</p>\
             <div class=\"grid\">\
               <div class=\"metric\"><strong>Route</strong><span>/visual/live-{section:04}</span></div>\
               <div class=\"metric\"><strong>Encoding</strong><span>gzip (RFC 9110)</span></div>\
               <div class=\"metric\"><strong>Status</strong><span>Verified section {section}</span></div>\
             </div>\
             <table><thead><tr><th>Case</th><th>Header</th><th>Expected</th></tr></thead>\
             <tbody>\
               <tr><td>Phone WebView</td><td>gzip, deflate, br</td><td>Compressed + Vary</td></tr>\
               <tr><td>Exclusion</td><td>gzip;q=0, *</td><td>Uncompressed + Vary</td></tr>\
               <tr><td>Unsupported</td><td>br, deflate</td><td>Uncompressed + Vary</td></tr>\
             </tbody></table>\
             <pre><code>GET /visual/page-{section:04}?gx-theme-menu=1&amp;gx-assets=1 HTTP/1.1\n\
             Accept-Encoding: gzip, deflate, br\n</code></pre>\
             </section>"
        ));
    }
    html.push_str("</main></body></html>");
    html
}

fn gunzip(bytes: &[u8]) -> Vec<u8> {
    let mut decoder = GzDecoder::new(bytes);
    let mut out = Vec::new();
    decoder.read_to_end(&mut out).expect("valid gzip stream");
    out
}

pub(crate) async fn publish_compression_report(state: &Arc<AppState>) -> String {
    let prepared =
        crate::visual_pages::prepare_page(&synthetic_live_page_html(), std::path::Path::new("/"))
            .expect("prepare synthetic Live page");
    let published = route_http(
        state.clone(),
        rpc_request(
            "/api/publishVisualPage",
            &state.auth_token,
            json!({
                "params": {
                    "title": "Live Page Compression Benchmark Report",
                    "html": prepared.html,
                }
            }),
        ),
        "publish-s6".to_string(),
    )
    .await;
    assert_eq!(published.response.status(), StatusCode::OK);
    response_json(published.response).await["result"]["id"]
        .as_str()
        .expect("page id")
        .to_string()
}

fn header_str(headers: &HeaderMap, name: header::HeaderName) -> Option<&str> {
    headers.get(name).and_then(|v| v.to_str().ok())
}

fn vary_tokens(headers: &HeaderMap) -> Vec<String> {
    headers
        .get_all(header::VARY)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|s| s.split(','))
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn direct_live_page_negotiates_gzip_preserves_headers_cache_and_fallbacks() {
    let temp = tempfile::tempdir().expect("tempdir");
    let state = test_app_state(get_gxserver_paths(Some(temp.path().join("home"))));
    let id = publish_compression_report(&state).await;
    let uri = format!("/visual/{id}?gx-theme-menu=1&gx-assets=1&gx-pictures=1080");

    // 1. Baseline uncompressed request (absent Accept-Encoding).
    let raw_req = Request::builder()
        .method(Method::GET)
        .uri(&uri)
        .header(header::HOST, "127.0.0.1:58744")
        .body(Body::empty())
        .unwrap();
    let raw_resp = handle_http_request(state.clone(), raw_req).await.unwrap();
    assert_eq!(raw_resp.status(), StatusCode::OK);
    assert!(header_str(raw_resp.headers(), header::CONTENT_ENCODING).is_none());
    assert!(vary_tokens(raw_resp.headers()).contains(&"accept-encoding".to_string()));
    let raw_csp = header_str(raw_resp.headers(), header::CONTENT_SECURITY_POLICY)
        .expect("CSP")
        .to_string();
    let raw_ct = header_str(raw_resp.headers(), header::CONTENT_TYPE)
        .expect("content-type")
        .to_string();
    let raw_cc = header_str(raw_resp.headers(), header::CACHE_CONTROL)
        .expect("cache-control")
        .to_string();
    let raw_len_hdr = header_str(raw_resp.headers(), header::CONTENT_LENGTH)
        .expect("content-length")
        .parse::<usize>()
        .unwrap();
    let raw_bytes = axum::body::to_bytes(raw_resp.into_body(), 16 << 20)
        .await
        .unwrap();
    assert_eq!(raw_len_hdr, raw_bytes.len());
    assert!(
        raw_bytes.len() > 400_000,
        "synthetic Live page should be representative (>400 KB), got {}",
        raw_bytes.len()
    );

    // 2. Phone WebView request (`Accept-Encoding: gzip, deflate, br`): cold gzip cache fill.
    let gz_req = Request::builder()
        .method(Method::GET)
        .uri(&uri)
        .header(header::HOST, "127.0.0.1:58744")
        .header(header::ACCEPT_ENCODING, "gzip, deflate, br")
        .body(Body::empty())
        .unwrap();
    let gz_resp = handle_http_request(state.clone(), gz_req).await.unwrap();
    assert_eq!(gz_resp.status(), StatusCode::OK);
    assert_eq!(
        header_str(gz_resp.headers(), header::CONTENT_ENCODING),
        Some("gzip")
    );
    assert_eq!(
        header_str(gz_resp.headers(), header::CONTENT_SECURITY_POLICY),
        Some(raw_csp.as_str())
    );
    assert_eq!(
        header_str(gz_resp.headers(), header::CONTENT_TYPE),
        Some(raw_ct.as_str())
    );
    assert_eq!(
        header_str(gz_resp.headers(), header::CACHE_CONTROL),
        Some(raw_cc.as_str())
    );
    assert_eq!(
        header_str(gz_resp.headers(), header::X_CONTENT_TYPE_OPTIONS),
        Some("nosniff")
    );
    assert_eq!(
        header_str(gz_resp.headers(), header::REFERRER_POLICY),
        Some("no-referrer")
    );
    assert!(vary_tokens(gz_resp.headers()).contains(&"accept-encoding".to_string()));
    let gz_len_hdr = header_str(gz_resp.headers(), header::CONTENT_LENGTH)
        .expect("compressed content-length")
        .parse::<usize>()
        .unwrap();
    let gz_bytes = axum::body::to_bytes(gz_resp.into_body(), 16 << 20)
        .await
        .unwrap();
    assert_eq!(gz_len_hdr, gz_bytes.len());
    assert!(
        gz_bytes.len() * 3 < raw_bytes.len(),
        "expected >66% compression savings, raw={} gz={}",
        raw_bytes.len(),
        gz_bytes.len()
    );
    assert_eq!(
        gunzip(&gz_bytes),
        raw_bytes.as_ref(),
        "decoded gzip content must be byte-for-byte identical to uncompressed Live page"
    );

    // 3. Warm serve_lane cache hit for gzip, followed by uncompressed request (cache separation).
    let gz_warm = handle_http_request(
        state.clone(),
        Request::builder()
            .method(Method::GET)
            .uri(&uri)
            .header(header::HOST, "127.0.0.1:58744")
            .header(header::ACCEPT_ENCODING, "x-gzip")
            .body(Body::empty())
            .unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(
        header_str(gz_warm.headers(), header::CONTENT_ENCODING),
        Some("gzip")
    );
    let gz_warm_bytes = axum::body::to_bytes(gz_warm.into_body(), 16 << 20)
        .await
        .unwrap();
    assert_eq!(gz_warm_bytes, gz_bytes);

    let raw_after_gz = handle_http_request(
        state.clone(),
        Request::builder()
            .method(Method::GET)
            .uri(&uri)
            .header(header::HOST, "127.0.0.1:58744")
            .body(Body::empty())
            .unwrap(),
    )
    .await
    .unwrap();
    assert!(header_str(raw_after_gz.headers(), header::CONTENT_ENCODING).is_none());
    let raw_after_gz_bytes = axum::body::to_bytes(raw_after_gz.into_body(), 16 << 20)
        .await
        .unwrap();
    assert_eq!(raw_after_gz_bytes, raw_bytes);

    // 4. Unsupported, excluded (q=0), identity-preferred, and Range requests stay uncompressed.
    for (label, ae, range) in [
        ("unsupported br+deflate", Some("br, deflate"), None),
        ("explicit q=0", Some("gzip;q=0"), None),
        ("q=0 overrides wildcard", Some("gzip;q=0, *"), None),
        ("wildcard q=0", Some("*;q=0"), None),
        ("x-gzip q=0", Some("x-gzip;q=0"), None),
        (
            "identity preferred",
            Some("gzip;q=0.5, identity;q=1.0"),
            None,
        ),
        ("range request", Some("gzip, deflate"), Some("bytes=0-1023")),
    ] {
        let mut builder = Request::builder()
            .method(Method::GET)
            .uri(&uri)
            .header(header::HOST, "127.0.0.1:58744");
        if let Some(ae) = ae {
            builder = builder.header(header::ACCEPT_ENCODING, ae);
        }
        if let Some(range) = range {
            builder = builder.header(header::RANGE, range);
        }
        let resp = handle_http_request(state.clone(), builder.body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "{label}");
        assert!(
            header_str(resp.headers(), header::CONTENT_ENCODING).is_none(),
            "{label} must not be compressed"
        );
        assert!(
            vary_tokens(resp.headers()).contains(&"accept-encoding".to_string()),
            "{label} must keep Vary: Accept-Encoding"
        );
        let body = axum::body::to_bytes(resp.into_body(), 16 << 20)
            .await
            .unwrap();
        assert_eq!(body, raw_bytes, "{label}");
    }

    // 5. Wildcard `*` and CORS `Origin` + `x-gxserver-compress: gzip` (must never double-compress
    //    and must merge `Vary` cleanly).
    let cors_gz = handle_http_request(
        state.clone(),
        Request::builder()
            .method(Method::GET)
            .uri(&uri)
            .header(header::HOST, "127.0.0.1:58744")
            .header(header::ORIGIN, "http://127.0.0.1:4173")
            .header(header::ACCEPT_ENCODING, "*")
            .header(crate::server::link_compression::COMPRESS_HEADER, "gzip")
            .body(Body::empty())
            .unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(
        header_str(cors_gz.headers(), header::CONTENT_ENCODING),
        Some("gzip")
    );
    let vary = vary_tokens(cors_gz.headers());
    assert!(vary.contains(&"accept-encoding".to_string()), "{vary:?}");
    assert!(vary.contains(&"origin".to_string()), "{vary:?}");
    assert_eq!(
        vary.iter().filter(|v| *v == "accept-encoding").count(),
        1,
        "Vary must not duplicate Accept-Encoding: {vary:?}"
    );
    let cors_gz_bytes = axum::body::to_bytes(cors_gz.into_body(), 16 << 20)
        .await
        .unwrap();
    assert_eq!(gunzip(&cors_gz_bytes), raw_bytes.as_ref());

    // 6. Binary split picture asset on the same Live page is NOT compressed.
    let raw_html = String::from_utf8(raw_bytes.to_vec()).unwrap();
    let asset_needle = format!("src=\"/visual/{id}/asset/");
    let asset_start = raw_html
        .find(&asset_needle)
        .expect("split asset path in HTML")
        + "src=\"".len();
    let asset_end = asset_start + format!("/visual/{id}/asset/").len() + 32;
    let asset_path = &raw_html[asset_start..asset_end];
    let asset_resp = handle_http_request(
        state.clone(),
        Request::builder()
            .method(Method::GET)
            .uri(asset_path)
            .header(header::ACCEPT_ENCODING, "gzip, deflate, br")
            .body(Body::empty())
            .unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(asset_resp.status(), StatusCode::OK);
    assert_eq!(
        header_str(asset_resp.headers(), header::CONTENT_TYPE),
        Some("image/png")
    );
    assert!(
        header_str(asset_resp.headers(), header::CONTENT_ENCODING).is_none(),
        "binary image assets must never be compressed"
    );
    let asset_bytes = axum::body::to_bytes(asset_resp.into_body(), 4 << 20)
        .await
        .unwrap();
    assert!(asset_bytes.starts_with(b"\x89PNG\r\n\x1a\n"));

    // 7. Exported Live page (`GET /visual/<id>/export`) negotiates gzip cleanly.
    let export_raw = handle_http_request(
        state.clone(),
        Request::builder()
            .method(Method::GET)
            .uri(format!("/visual/{id}/export"))
            .body(Body::empty())
            .unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(export_raw.status(), StatusCode::OK);
    assert!(header_str(export_raw.headers(), header::CONTENT_ENCODING).is_none());
    assert!(vary_tokens(export_raw.headers()).contains(&"accept-encoding".to_string()));
    let export_raw_bytes = axum::body::to_bytes(export_raw.into_body(), 16 << 20)
        .await
        .unwrap();

    let export_gz = handle_http_request(
        state.clone(),
        Request::builder()
            .method(Method::GET)
            .uri(format!("/visual/{id}/export"))
            .header(header::ACCEPT_ENCODING, "gzip")
            .body(Body::empty())
            .unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(export_gz.status(), StatusCode::OK);
    assert_eq!(
        header_str(export_gz.headers(), header::CONTENT_ENCODING),
        Some("gzip")
    );
    assert!(header_str(export_gz.headers(), header::CONTENT_DISPOSITION)
        .is_some_and(|v| v.starts_with("attachment; filename=")));
    let export_gz_bytes = axum::body::to_bytes(export_gz.into_body(), 16 << 20)
        .await
        .unwrap();
    assert!(export_gz_bytes.len() * 3 < export_raw_bytes.len());
    assert_eq!(gunzip(&export_gz_bytes), export_raw_bytes.as_ref());
}

#[tokio::test(flavor = "multi_thread")]
async fn relayed_live_page_compresses_both_legs_without_double_compression_or_breaking_access() {
    let _serial = crate::connected_computers::tests::serial();
    crate::connected_computers::tests::reset();
    // Peer B hosts the Live page on its peer listener; local A relays `/linked/<B>/visual/<id>`.
    let temp_a = tempfile::tempdir().expect("temp A");
    let temp_b = tempfile::tempdir().expect("temp B");
    let state_a = test_app_state_for(get_gxserver_paths(Some(temp_a.path().join("home"))), "S6A");
    let state_b = test_app_state_for(get_gxserver_paths(Some(temp_b.path().join("home"))), "S6B");
    let page_id = publish_compression_report(&state_b).await;

    // Bind B's peer listener (`handle_peer_http_request`) and A's main listener (`handle_http_request`).
    let peer_listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind B peer");
    let peer_port = peer_listener.local_addr().unwrap().port();
    let peer_state = state_b.clone();
    let peer_app = axum::Router::new().fallback_service(tower::service_fn(move |request| {
        super::peer_http::handle_peer_http_request(peer_state.clone(), request)
    }));
    let peer_task = tokio::spawn(async move {
        let _ = axum::serve(
            peer_listener,
            peer_app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await;
    });

    let local_listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind A local");
    let local_port = local_listener.local_addr().unwrap().port();
    let local_state = state_a.clone();
    let local_app = axum::Router::new().fallback_service(tower::service_fn(move |request| {
        handle_http_request(local_state.clone(), request)
    }));
    let local_task = tokio::spawn(async move {
        let _ = axum::serve(
            local_listener,
            local_app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await;
    });

    // Issue peer grant from B to A, and register B in A's connected computers registry.
    let grant_resp = route_http(
        state_b.clone(),
        rpc_request(
            "/api/issueComputerGrant",
            &state_b.auth_token,
            json!({
                "params": {
                    "serverId": "S6A",
                    "name": "Local A",
                    "agentAccess": true,
                    "rotate": false,
                }
            }),
        ),
        "grant".to_string(),
    )
    .await;
    assert_eq!(grant_resp.response.status(), StatusCode::OK);
    let peer_token = response_json(grant_resp.response).await["result"]["peerToken"]
        .as_str()
        .expect("peer token")
        .to_string();

    let reg_resp = route_http(
        state_a.clone(),
        rpc_request(
            "/api/registerConnectedComputer",
            &state_a.auth_token,
            json!({
                "params": {
                    "serverId": "S6B",
                    "name": "Peer B",
                    "baseUrl": format!("http://127.0.0.1:{peer_port}"),
                    "token": peer_token,
                    "agentAccess": true,
                }
            }),
        ),
        "register".to_string(),
    )
    .await;
    assert_eq!(reg_resp.response.status(), StatusCode::OK);

    // 1. Verify Leg 1 directly on B's peer listener:
    //    - Missing token is still refused (401).
    let unauth_peer = super::peer_http::handle_peer_http_request(
        state_b.clone(),
        Request::builder()
            .method(Method::GET)
            .uri(format!("/peer-page/S6B/visual/{page_id}"))
            .header(crate::visual_pages::computer::PORT, local_port.to_string())
            .header(header::ACCEPT_ENCODING, "gzip")
            .body(Body::empty())
            .unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(unauth_peer.status(), StatusCode::UNAUTHORIZED);

    //    - Valid peer token + Accept-Encoding: gzip compresses Leg 1 on the peer listener.
    let auth_peer = super::peer_http::handle_peer_http_request(
        state_b.clone(),
        Request::builder()
            .method(Method::GET)
            .uri(format!("/peer-page/S6B/visual/{page_id}?gx-assets=1"))
            .header(header::AUTHORIZATION, format!("Bearer {peer_token}"))
            .header(crate::visual_pages::computer::PORT, local_port.to_string())
            .header(header::ACCEPT_ENCODING, "gzip")
            .body(Body::empty())
            .unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(auth_peer.status(), StatusCode::OK);
    assert_eq!(
        header_str(auth_peer.headers(), header::CONTENT_ENCODING),
        Some("gzip")
    );
    assert!(vary_tokens(auth_peer.headers()).contains(&"accept-encoding".to_string()));
    let peer_gz = axum::body::to_bytes(auth_peer.into_body(), 16 << 20)
        .await
        .unwrap();
    let peer_decoded = gunzip(&peer_gz);
    assert!(String::from_utf8(peer_decoded.clone())
        .unwrap()
        .contains("Live Page Compression Benchmark Report"));

    // 2. Verify Leg 2 via A's `/linked/S6B/visual/<id>` over real loopback TCP:
    //    Use raw HTTP over TCP (via tokio::net::TcpStream or ureq) to inspect exact wire headers/bytes.
    let linked_path = format!("/linked/S6B/visual/{page_id}?gx-theme-menu=1&gx-assets=1");

    // 2a. Uncompressed downstream client (no Accept-Encoding).
    let (raw_status, raw_headers, raw_body) = raw_http_get(local_port, &linked_path, &[]).await;
    assert_eq!(raw_status, 200);
    assert!(
        !raw_headers.contains_key("content-encoding"),
        "absent Accept-Encoding must stay uncompressed: {raw_headers:?}"
    );
    assert!(
        raw_headers
            .get("vary")
            .is_some_and(|v| v.to_ascii_lowercase().contains("accept-encoding")),
        "missing Vary: Accept-Encoding: {raw_headers:?}"
    );

    // 2b. Compressed downstream client (`Accept-Encoding: gzip, deflate, br`).
    let (gz_status, gz_headers, gz_body) = raw_http_get(
        local_port,
        &linked_path,
        &[("Accept-Encoding", "gzip, deflate, br")],
    )
    .await;
    assert_eq!(gz_status, 200);
    assert_eq!(
        gz_headers.get("content-encoding").map(String::as_str),
        Some("gzip")
    );
    assert_eq!(
        gz_headers.get("content-length").map(String::as_str),
        Some(gz_body.len().to_string().as_str())
    );
    assert!(
        gz_body.len() * 3 < raw_body.len(),
        "expected >66% relayed savings, raw={} gz={}",
        raw_body.len(),
        gz_body.len()
    );
    // Single gunzip MUST match raw_body byte-for-byte (proves NO double compression across Leg 1 + Leg 2).
    assert_eq!(gunzip(&gz_body), raw_body);

    // 2c. Downstream client excluding gzip (`gzip;q=0`) or requesting unsupported `br` gets uncompressed.
    for ae in ["gzip;q=0", "gzip;q=0, *", "br, deflate"] {
        let (st, hdrs, body) =
            raw_http_get(local_port, &linked_path, &[("Accept-Encoding", ae)]).await;
        assert_eq!(st, 200, "{ae}");
        assert!(!hdrs.contains_key("content-encoding"), "{ae}");
        assert_eq!(body, raw_body, "{ae}");
    }

    // 2d. Relayed binary image asset stays uncompressed.
    let raw_html = String::from_utf8(raw_body.clone()).unwrap();
    let asset_prefix = format!("/linked/S6B/visual/{page_id}/asset/");
    let asset_needle = format!("src=\"{asset_prefix}");
    let asset_start = raw_html
        .find(&asset_needle)
        .expect("relayed split asset path in HTML")
        + "src=\"".len();
    let asset_path = &raw_html[asset_start..asset_start + asset_prefix.len() + 32];
    let (asset_status, asset_hdrs, asset_body) = raw_http_get(
        local_port,
        asset_path,
        &[("Accept-Encoding", "gzip, deflate, br")],
    )
    .await;
    assert_eq!(asset_status, 200);
    assert_eq!(
        asset_hdrs.get("content-type").map(String::as_str),
        Some("image/png")
    );
    assert!(
        !asset_hdrs.contains_key("content-encoding"),
        "relayed binary image must not be compressed"
    );
    assert!(asset_body.starts_with(b"\x89PNG\r\n\x1a\n"));

    // 3. Verify `ureq` (`answering_agent()`) transparently decodes compressed `/linked/...` HTML.
    let ureq_url = format!("http://127.0.0.1:{local_port}{linked_path}");
    let ureq_body = tokio::task::spawn_blocking(move || {
        let mut resp = crate::http_agent::answering_agent()
            .get(&ureq_url)
            .call()
            .expect("ureq get");
        assert_eq!(resp.status(), StatusCode::OK);
        resp.body_mut()
            .with_config()
            .limit(16 << 20)
            .read_to_vec()
            .expect("read body")
    })
    .await
    .unwrap();
    assert_eq!(ureq_body, raw_body);

    peer_task.abort();
    local_task.abort();
}

/// Minimal raw HTTP/1.1 GET over loopback TCP that does NO automatic decompression, so tests can
/// assert exact wire headers (`Content-Encoding`, `Content-Length`, `Vary`) and wire byte counts.
pub(crate) async fn raw_http_get(
    port: u16,
    path: &str,
    headers: &[(&str, &str)],
) -> (u16, std::collections::HashMap<String, String>, Vec<u8>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect loopback");
    let mut req = format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n");
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("\r\n");
    stream.write_all(req.as_bytes()).await.expect("write req");

    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.expect("read resp");
    let sep = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("http header separator");
    let head = std::str::from_utf8(&raw[..sep]).expect("utf8 headers");
    let mut lines = head.split("\r\n");
    let status_line = lines.next().expect("status line");
    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .expect("status code")
        .parse()
        .expect("u16 status");
    let mut map = std::collections::HashMap::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            let key = name.trim().to_ascii_lowercase();
            let val = value.trim().to_string();
            map.entry(key)
                .and_modify(|existing: &mut String| {
                    existing.push_str(", ");
                    existing.push_str(&val);
                })
                .or_insert(val);
        }
    }
    (status, map, raw[sep + 4..].to_vec())
}

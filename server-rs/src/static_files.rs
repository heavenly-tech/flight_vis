//! Static file serving with byte-parity semantics to the Node implementation:
//! path-traversal guard, MIME map, SPA fallback to index.html, and
//! cache-control rules (immutable hashed / Cesium / brand assets, no-cache HTML).
//!
//! Built `dist/*.html` without a row in [`crate::html_csp::HTML_CSP_ROUTE_TABLE`] fail closed with HTTP 500 (not served unlabeled).
use axum::{
    body::Body,
    http::{header, HeaderMap, StatusCode},
};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use tokio::fs::File;
use tokio::io::AsyncReadExt;
use tokio_util::io::ReaderStream;

use crate::html_csp::{csp_for_dist_relative, csp_for_spa_fallback, SENSITIVE_REFERRER_POLICY};

fn mime_for(ext: &str) -> &'static str {
    match ext {
        "css" => "text/css; charset=utf-8",
        "gpx" => "application/gpx+xml",
        "html" => "text/html; charset=utf-8",
        "ico" => "image/x-icon",
        "js" => "text/javascript; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "png" => "image/png",
        "svg" => "image/svg+xml",
        "wasm" => "application/wasm",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "apk" => "application/vnd.android.package-archive",
        _ => "application/octet-stream",
    }
}

/// Collapse `//`, `/./`, and trailing slashes in a URL path (no filesystem join).
pub fn normalize_url_path(url_path: &str) -> Option<String> {
    let trimmed = url_path.trim();
    if trimmed.is_empty() || !trimmed.starts_with('/') {
        return None;
    }
    let mut parts: Vec<&str> = Vec::new();
    for part in trimmed.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            return None;
        }
        parts.push(part);
    }
    if parts.is_empty() {
        return None;
    }
    Some(format!("/{}", parts.join("/")))
}

/// Mirror of the Node guard: strip leading slashes, drop `.` segments, and
/// refuse to serve anything escaping the directory (any `..` segment).
fn safe_join(dist_dir: &Path, url_path: &str) -> Option<PathBuf> {
    let trimmed = url_path.trim_start_matches('/');
    if trimmed.is_empty() {
        return None;
    }
    let mut joined = PathBuf::from(dist_dir);
    for part in trimmed.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            return None;
        }
        joined.push(part);
    }
    // mirrors the Node startsWith(distDir) containment check
    if !joined.starts_with(dist_dir) {
        return None;
    }
    Some(joined)
}

/// Faithful port of the Node regex `/-[A-Za-z0-9_-]{6,}\.[a-z0-9]+$/`
/// (unanchored search): a dash, 6+ name chars, a dot, lowercase extension.
fn is_hashed_asset(relative: &str) -> bool {
    let bytes = relative.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'-' {
            let mut j = i + 1;
            while j < bytes.len()
                && matches!(bytes[j], b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-')
            {
                j += 1;
            }
            if j - (i + 1) >= 6 && j < bytes.len() && bytes[j] == b'.' {
                let mut k = j + 1;
                while k < bytes.len() && matches!(bytes[k], b'a'..=b'z' | b'0'..=b'9') {
                    k += 1;
                }
                if k - (j + 1) >= 1 && k == bytes.len() {
                    return true;
                }
            }
        }
        i += 1;
    }
    false
}

fn is_geoid_asset(relative: &str) -> bool {
    relative.starts_with("geoid/")
}

fn is_cesium_static(relative: &str) -> bool {
    relative.starts_with("cesiumStatic/")
}

fn is_brand_asset(relative: &str) -> bool {
    relative.starts_with("assets/brand/")
}

fn ext_of(relative: &str) -> &str {
    relative.rsplit('.').next().unwrap_or("")
}

fn is_html(relative: &str) -> bool {
    ext_of(relative).eq_ignore_ascii_case("html")
}

fn is_compressible(relative: &str) -> bool {
    if is_geoid_asset(relative) {
        return true;
    }
    matches!(
        ext_of(relative).to_ascii_lowercase().as_str(),
        "css" | "html" | "js" | "json" | "map" | "mjs" | "svg" | "txt" | "wasm" | "xml" | "gpx"
    )
}

/// `/app/*` paths with a file extension must not fall back to the SPA when the file is absent.
fn is_app_extension_path(url_path: &str) -> bool {
    let trimmed = url_path.trim_start_matches('/');
    if !trimmed.starts_with("app/") {
        return false;
    }
    trimmed
        .rsplit('/')
        .next()
        .map(|name| name.contains('.'))
        .unwrap_or(false)
}

fn accepts_encoding(headers: &HeaderMap) -> &'static str {
    headers
        .get(header::ACCEPT_ENCODING)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.to_ascii_lowercase())
        .map(|v| {
            if v.contains("br") {
                "br"
            } else if v.contains("gzip") {
                "gzip"
            } else {
                "identity"
            }
        })
        .unwrap_or("identity")
}

fn sidecar_path(base: &Path, encoding: &str) -> PathBuf {
    let suffix = match encoding {
        "br" => ".br",
        "gzip" => ".gz",
        _ => return base.to_path_buf(),
    };
    PathBuf::from(format!("{}{}", base.to_string_lossy(), suffix))
}

pub const HTML_REFERRER_POLICY: &str = "strict-origin-when-cross-origin";
const APK_CONTENT_DISPOSITION: &str = "attachment; filename=\"flightvis.apk\"";

fn cache_for(relative: &str) -> &'static str {
    let trimmed = relative.trim_start_matches('/');
    if trimmed == "app/app-release.json" || is_html(relative) {
        "no-cache"
    } else if is_geoid_asset(relative) {
        "public, max-age=31536000"
    } else if is_cesium_static(relative) || is_brand_asset(relative) || is_hashed_asset(relative) {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    }
}

async fn file_etag(path: &Path) -> Result<String, StatusCode> {
    let mut file = File::open(path).await.map_err(|_| StatusCode::NOT_FOUND)?;
    let meta = file.metadata().await.map_err(|_| StatusCode::NOT_FOUND)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file
            .read(&mut buf)
            .await
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    let len = meta.len();
    Ok(format!("\"{digest:x}-{len}\""))
}

fn header_str(headers: &HeaderMap, name: header::HeaderName) -> Option<&str> {
    headers.get(name).and_then(|v| v.to_str().ok())
}

struct FileResponseOpts<'a> {
    path: &'a Path,
    content_type: &'a str,
    cache: &'a str,
    etag: &'a str,
    content_encoding: Option<&'a str>,
    content_disposition: Option<&'a str>,
    vary_encoding: bool,
    not_modified: bool,
    sized_body: Option<Vec<u8>>,
    html_csp: Option<&'static str>,
    referrer_policy: &'static str,
}

async fn file_response(opts: FileResponseOpts<'_>) -> Result<axum::response::Response, StatusCode> {
    if opts.not_modified {
        let mut builder = axum::response::Response::builder().status(StatusCode::NOT_MODIFIED);
        builder = builder
            .header(header::CACHE_CONTROL, opts.cache)
            .header(header::ETAG, opts.etag);
        if opts.vary_encoding {
            builder = builder.header(header::VARY, "Accept-Encoding");
        }
        return builder
            .body(Body::empty())
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR);
    }

    let (body, content_length) = if let Some(bytes) = opts.sized_body {
        let len = bytes.len();
        (Body::from(bytes), Some(len))
    } else {
        let file = File::open(opts.path)
            .await
            .map_err(|_| StatusCode::NOT_FOUND)?;
        (Body::from_stream(ReaderStream::new(file)), None)
    };
    let mut builder = axum::response::Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, opts.content_type)
        .header(header::CACHE_CONTROL, opts.cache)
        .header(header::ETAG, opts.etag);
    if let Some(csp) = opts.html_csp {
        builder = builder
            .header(header::CONTENT_SECURITY_POLICY, csp)
            .header(header::REFERRER_POLICY, opts.referrer_policy);
    }
    if let Some(len) = content_length {
        builder = builder.header(header::CONTENT_LENGTH, len.to_string());
    }
    if let Some(enc) = opts.content_encoding {
        builder = builder.header(header::CONTENT_ENCODING, enc);
    }
    if let Some(disposition) = opts.content_disposition {
        builder = builder.header(header::CONTENT_DISPOSITION, disposition);
    }
    if opts.vary_encoding {
        builder = builder.header(header::VARY, "Accept-Encoding");
    }
    builder
        .body(body)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
}

fn html_referrer_policy_for(relative: &str) -> &'static str {
    if relative == "embed-3d.html" {
        SENSITIVE_REFERRER_POLICY
    } else {
        HTML_REFERRER_POLICY
    }
}

pub async fn serve(
    dist_dir: &Path,
    url_path: &str,
    headers: &HeaderMap,
) -> Result<axum::response::Response, StatusCode> {
    let is_embed_3d_alias = normalize_url_path(url_path).as_deref() == Some("/embed/3d");
    let effective_url_path = if is_embed_3d_alias {
        "/embed-3d.html"
    } else {
        url_path
    };
    if let Some(joined) = safe_join(dist_dir, effective_url_path) {
        if tokio::fs::metadata(&joined)
            .await
            .map(|m| m.is_file())
            .unwrap_or(false)
        {
            let relative = joined
                .strip_prefix(dist_dir)
                .ok()
                .and_then(|p| p.to_str())
                .unwrap_or("");
            let cache = cache_for(relative);
            let geoid = is_geoid_asset(relative);
            let compressible = is_compressible(relative);
            let encoding = accepts_encoding(headers);
            let mut serve_path = joined.clone();
            let mut content_encoding: Option<&str> = None;
            let vary = compressible;
            if compressible && encoding != "identity" {
                let sidecar = sidecar_path(&joined, encoding);
                if tokio::fs::metadata(&sidecar)
                    .await
                    .map(|m| m.is_file())
                    .unwrap_or(false)
                {
                    serve_path = sidecar;
                    content_encoding = Some(if encoding == "br" { "br" } else { "gzip" });
                }
            }
            let etag = file_etag(&joined).await?;
            let if_none_match = header_str(headers, header::IF_NONE_MATCH);
            let not_modified = if_none_match == Some(etag.as_str());
            let sized_body = if geoid && !not_modified {
                Some(
                    tokio::fs::read(&serve_path)
                        .await
                        .map_err(|_| StatusCode::NOT_FOUND)?,
                )
            } else {
                None
            };
            let html_csp = if is_html(relative) {
                Some(
                    csp_for_dist_relative(relative)
                        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?,
                )
            } else {
                None
            };
            let content_disposition = if ext_of(relative).eq_ignore_ascii_case("apk") {
                Some(APK_CONTENT_DISPOSITION)
            } else {
                None
            };
            return file_response(FileResponseOpts {
                path: &serve_path,
                content_type: mime_for(&ext_of(relative).to_lowercase()),
                cache,
                etag: &etag,
                content_encoding,
                content_disposition,
                vary_encoding: vary,
                not_modified,
                sized_body,
                html_csp,
                referrer_policy: html_referrer_policy_for(relative),
            })
            .await;
        }
    }
    if is_embed_3d_alias || is_app_extension_path(url_path) {
        return Err(StatusCode::NOT_FOUND);
    }
    let index = dist_dir.join("index.html");
    if tokio::fs::metadata(&index)
        .await
        .map(|m| m.is_file())
        .unwrap_or(false)
    {
        let encoding = accepts_encoding(headers);
        let mut serve_path = index.clone();
        let mut content_encoding: Option<&str> = None;
        if encoding != "identity" {
            let sidecar = sidecar_path(&index, encoding);
            if tokio::fs::metadata(&sidecar)
                .await
                .map(|m| m.is_file())
                .unwrap_or(false)
            {
                serve_path = sidecar;
                content_encoding = Some(if encoding == "br" { "br" } else { "gzip" });
            }
        }
        let etag = file_etag(&index).await?;
        let if_none_match = header_str(headers, header::IF_NONE_MATCH);
        return file_response(FileResponseOpts {
            path: &serve_path,
            content_type: "text/html; charset=UTF-8",
            cache: "no-cache",
            etag: &etag,
            content_encoding,
            content_disposition: None,
            vary_encoding: true,
            not_modified: if_none_match == Some(etag.as_str()),
            sized_body: None,
            html_csp: Some(csp_for_spa_fallback()),
            referrer_policy: HTML_REFERRER_POLICY,
        })
        .await;
    }
    Err(StatusCode::INTERNAL_SERVER_ERROR)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::html_csp::{HTML_GLOBE_CSP, HTML_MAP_CSP, HTML_STRICT_CSP};
    use axum::http::HeaderValue;

    fn temp_dist() -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "flight-vis-static-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(dir.join("geoid")).unwrap();
        dir
    }

    #[test]
    fn normalize_url_path_collapses_admin_gate_variants() {
        assert_eq!(
            normalize_url_path("//club-admin-types.html"),
            Some("/club-admin-types.html".to_string())
        );
        assert_eq!(
            normalize_url_path("/./club-admin-types.html"),
            Some("/club-admin-types.html".to_string())
        );
        assert_eq!(
            normalize_url_path("/club-admin-types.html/"),
            Some("/club-admin-types.html".to_string())
        );
    }

    #[test]
    fn join_resolves_subpaths() {
        let dir = temp_dist();
        std::fs::create_dir_all(dir.join("assets")).unwrap();
        std::fs::write(dir.join("login.html"), "login").unwrap();
        std::fs::write(dir.join("assets/app.js"), "js").unwrap();

        let login = safe_join(&dir, "/login.html").expect("join must succeed");
        assert_eq!(login, dir.join("login.html"));
        assert!(login.is_file());

        let asset = safe_join(&dir, "/assets/app.js").expect("subpath must resolve");
        assert_eq!(asset, dir.join("assets/app.js"));
        assert!(asset.is_file());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hashed_asset_matches_node_regex() {
        assert!(is_hashed_asset("assets/main-B3-ZkIRo.js"));
        assert!(is_hashed_asset("assets/main-DsRi90xX.css"));
        assert!(!is_hashed_asset("index.html"));
        assert!(!is_hashed_asset("login.html"));
        assert!(!is_hashed_asset("cesiumStatic/Workers/worker.js"));
        assert!(!is_hashed_asset("a-b.js"));
        assert!(!is_hashed_asset("a-bcdefg.JS"));
    }

    #[tokio::test]
    async fn geoid_serves_cache_headers_and_br_encoding() {
        let dir = temp_dist();
        let bin = dir.join("geoid/egm96-025deg.bin");
        let payload = vec![0u8; 128];
        std::fs::write(&bin, &payload).unwrap();
        std::fs::write(bin.to_string_lossy().to_string() + ".br", b"br-payload").unwrap();

        let mut headers = HeaderMap::new();
        headers.insert(
            header::ACCEPT_ENCODING,
            HeaderValue::from_static("br, gzip"),
        );
        let res = serve(&dir, "/geoid/egm96-025deg.bin", &headers)
            .await
            .expect("geoid bin");
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(
            res.headers()
                .get(header::CACHE_CONTROL)
                .and_then(|v| v.to_str().ok()),
            Some("public, max-age=31536000")
        );
        assert!(res.headers().get(header::ETAG).is_some());
        assert_eq!(
            res.headers()
                .get(header::CONTENT_ENCODING)
                .and_then(|v| v.to_str().ok()),
            Some("br")
        );
        assert_eq!(
            res.headers()
                .get(header::VARY)
                .and_then(|v| v.to_str().ok()),
            Some("Accept-Encoding")
        );
        assert_eq!(
            res.headers()
                .get(header::CONTENT_LENGTH)
                .and_then(|v| v.to_str().ok()),
            Some("10")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn geoid_identity_sets_vary_and_content_length() {
        let dir = temp_dist();
        let bin = dir.join("geoid/grid.bin");
        std::fs::write(&bin, b"12345").unwrap();
        let res = serve(&dir, "/geoid/grid.bin", &HeaderMap::new())
            .await
            .expect("geoid");
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(
            res.headers()
                .get(header::VARY)
                .and_then(|v| v.to_str().ok()),
            Some("Accept-Encoding")
        );
        assert_eq!(
            res.headers()
                .get(header::CONTENT_LENGTH)
                .and_then(|v| v.to_str().ok()),
            Some("5")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn missing_app_apk_returns_404_not_spa() {
        let dir = temp_dist();
        std::fs::write(dir.join("index.html"), "<!doctype html><title>spa</title>").unwrap();
        let res = serve(&dir, "/app/flightvis.apk", &HeaderMap::new()).await;
        assert!(matches!(res, Err(StatusCode::NOT_FOUND)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn present_app_apk_serves_apk_mime() {
        let dir = temp_dist();
        std::fs::create_dir_all(dir.join("app")).unwrap();
        std::fs::write(dir.join("app/flightvis.apk"), b"PK-fake").unwrap();
        std::fs::write(dir.join("index.html"), "x").unwrap();
        let res = serve(&dir, "/app/flightvis.apk", &HeaderMap::new())
            .await
            .expect("apk");
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(
            res.headers()
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok()),
            Some("application/vnd.android.package-archive")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn present_app_apk_has_single_content_type_and_attachment_disposition() {
        let dir = temp_dist();
        std::fs::create_dir_all(dir.join("app")).unwrap();
        std::fs::write(dir.join("app/flightvis.apk"), b"PK-fake").unwrap();
        std::fs::write(dir.join("index.html"), "x").unwrap();
        let res = serve(&dir, "/app/flightvis.apk", &HeaderMap::new())
            .await
            .expect("apk");
        assert_eq!(res.status(), StatusCode::OK);
        let content_types: Vec<_> = res
            .headers()
            .get_all(header::CONTENT_TYPE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .collect();
        assert_eq!(
            content_types,
            vec!["application/vnd.android.package-archive"]
        );
        assert_eq!(
            res.headers()
                .get(header::CONTENT_DISPOSITION)
                .and_then(|v| v.to_str().ok()),
            Some("attachment; filename=\"flightvis.apk\"")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn serve_login_html_uses_strict_csp() {
        let dir = temp_dist();
        std::fs::write(dir.join("login.html"), "<!doctype html>").unwrap();
        let res = serve(&dir, "/login.html", &HeaderMap::new())
            .await
            .expect("login.html");
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(
            res.headers()
                .get(header::CONTENT_SECURITY_POLICY)
                .and_then(|v| v.to_str().ok()),
            Some(HTML_STRICT_CSP)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn serve_tile_map_html_uses_map_csp() {
        let dir = temp_dist();
        for file in ["club-admin-map.html", "public-map.html"] {
            std::fs::write(dir.join(file), "<!doctype html>").unwrap();
            let res = serve(&dir, &format!("/{file}"), &HeaderMap::new())
                .await
                .expect(file);
            assert_eq!(res.status(), StatusCode::OK, "{file}");
            assert_eq!(
                res.headers()
                    .get(header::CONTENT_SECURITY_POLICY)
                    .and_then(|v| v.to_str().ok()),
                Some(HTML_MAP_CSP),
                "{file} must use HTML_MAP_CSP"
            );
        }
        std::fs::write(dir.join("club-screen.html"), "<!doctype html>").unwrap();
        let kiosk = serve(&dir, "/club-screen.html", &HeaderMap::new())
            .await
            .expect("club-screen.html");
        assert_eq!(kiosk.status(), StatusCode::OK);
        assert_eq!(
            kiosk
                .headers()
                .get(header::CONTENT_SECURITY_POLICY)
                .and_then(|v| v.to_str().ok()),
            Some(HTML_GLOBE_CSP),
            "club-screen.html must use HTML_GLOBE_CSP"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn spa_fallback_uses_globe_csp() {
        let dir = temp_dist();
        std::fs::write(dir.join("index.html"), "<!doctype html>").unwrap();
        let res = serve(&dir, "/vuelo-5", &HeaderMap::new())
            .await
            .expect("spa");
        assert_eq!(
            res.headers()
                .get(header::CONTENT_SECURITY_POLICY)
                .and_then(|v| v.to_str().ok()),
            Some(HTML_GLOBE_CSP)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn geoid_returns_304_when_etag_matches() {
        let dir = temp_dist();
        let bin = dir.join("geoid/grid.bin");
        std::fs::write(&bin, b"abc").unwrap();
        let etag = file_etag(&bin).await.unwrap();

        let mut headers = HeaderMap::new();
        headers.insert(header::IF_NONE_MATCH, HeaderValue::from_str(&etag).unwrap());
        let res = serve(&dir, "/geoid/grid.bin", &headers)
            .await
            .expect("geoid");
        assert_eq!(res.status(), StatusCode::NOT_MODIFIED);
        assert_eq!(
            res.headers()
                .get(header::ETAG)
                .and_then(|v| v.to_str().ok()),
            Some(etag.as_str())
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn app_release_json_no_cache() {
        let dir = temp_dist();
        std::fs::create_dir_all(dir.join("app")).unwrap();
        std::fs::write(
            dir.join("app/app-release.json"),
            r#"{"available":true,"version":"1.0.0","sha256":null,"apkUrl":"/app/flightvis.apk"}"#,
        )
        .unwrap();

        let res = serve(&dir, "/app/app-release.json", &HeaderMap::new())
            .await
            .expect("app-release.json");
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(
            res.headers()
                .get(header::CACHE_CONTROL)
                .and_then(|v| v.to_str().ok()),
            Some("no-cache")
        );

        // Also verify hashed assets still get immutable caching
        std::fs::create_dir_all(dir.join("assets")).unwrap();
        std::fs::write(dir.join("assets/index-AbCdEf12.js"), "console.log('hi');").unwrap();
        let res2 = serve(&dir, "/assets/index-AbCdEf12.js", &HeaderMap::new())
            .await
            .expect("hashed asset");
        assert_eq!(res2.status(), StatusCode::OK);
        assert_eq!(
            res2.headers()
                .get(header::CACHE_CONTROL)
                .and_then(|v| v.to_str().ok()),
            Some("public, max-age=31536000, immutable")
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn serve_embed_3d_uses_globe_csp_no_referrer_and_no_cache() {
        let dir = temp_dist();
        std::fs::write(
            dir.join("embed-3d.html"),
            "<!doctype html><title>3d</title>",
        )
        .unwrap();
        std::fs::write(dir.join("index.html"), "<!doctype html><title>spa</title>").unwrap();

        for path in ["/embed/3d", "/embed/3d/", "/embed-3d.html"] {
            let res = serve(&dir, path, &HeaderMap::new())
                .await
                .expect("embed-3d route");
            assert_eq!(res.status(), StatusCode::OK, "{path}");
            assert_eq!(
                res.headers()
                    .get(header::CONTENT_SECURITY_POLICY)
                    .and_then(|v| v.to_str().ok()),
                Some(HTML_GLOBE_CSP),
                "{path} CSP"
            );
            assert_eq!(
                res.headers()
                    .get(header::REFERRER_POLICY)
                    .and_then(|v| v.to_str().ok()),
                Some(SENSITIVE_REFERRER_POLICY),
                "{path} Referrer-Policy"
            );
            assert_eq!(
                res.headers()
                    .get(header::CACHE_CONTROL)
                    .and_then(|v| v.to_str().ok()),
                Some("no-cache"),
                "{path} Cache-Control"
            );
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn missing_embed_3d_returns_404_not_spa() {
        let dir = temp_dist();
        std::fs::write(dir.join("index.html"), "<!doctype html><title>spa</title>").unwrap();
        let res = serve(&dir, "/embed/3d", &HeaderMap::new()).await;
        assert!(matches!(res, Err(StatusCode::NOT_FOUND)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn html_stays_no_cache_with_csp_and_br_sidecar() {
        let dir = temp_dist();
        std::fs::write(
            dir.join("login.html"),
            "<!doctype html><title>login</title>",
        )
        .unwrap();
        std::fs::write(
            dir.join("login.html.br"),
            b"br-login-payload-not-html-bytes",
        )
        .unwrap();

        let mut headers = HeaderMap::new();
        headers.insert(
            header::ACCEPT_ENCODING,
            HeaderValue::from_static("br, gzip"),
        );
        let res = serve(&dir, "/login.html", &headers)
            .await
            .expect("login.html");
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(
            res.headers()
                .get(header::CACHE_CONTROL)
                .and_then(|v| v.to_str().ok()),
            Some("no-cache")
        );
        assert_eq!(
            res.headers()
                .get(header::CONTENT_SECURITY_POLICY)
                .and_then(|v| v.to_str().ok()),
            Some(HTML_STRICT_CSP)
        );
        assert_eq!(
            res.headers()
                .get(header::REFERRER_POLICY)
                .and_then(|v| v.to_str().ok()),
            Some(HTML_REFERRER_POLICY)
        );
        assert_eq!(
            res.headers()
                .get(header::CONTENT_ENCODING)
                .and_then(|v| v.to_str().ok()),
            Some("br")
        );
        assert_eq!(
            res.headers()
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok()),
            Some("text/html; charset=utf-8")
        );
        assert_eq!(
            res.headers()
                .get(header::VARY)
                .and_then(|v| v.to_str().ok()),
            Some("Accept-Encoding")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn cesium_static_and_brand_use_immutable_long_cache() {
        let dir = temp_dist();
        std::fs::create_dir_all(dir.join("cesiumStatic/Workers")).unwrap();
        std::fs::create_dir_all(dir.join("assets/brand")).unwrap();
        std::fs::write(dir.join("cesiumStatic/Workers/worker.js"), "cesium").unwrap();
        std::fs::write(dir.join("assets/brand/flightvis-logo.svg"), "<svg/>").unwrap();

        let cesium = serve(&dir, "/cesiumStatic/Workers/worker.js", &HeaderMap::new())
            .await
            .expect("cesium");
        assert_eq!(cesium.status(), StatusCode::OK);
        assert_eq!(
            cesium
                .headers()
                .get(header::CACHE_CONTROL)
                .and_then(|v| v.to_str().ok()),
            Some("public, max-age=31536000, immutable")
        );

        let brand = serve(&dir, "/assets/brand/flightvis-logo.svg", &HeaderMap::new())
            .await
            .expect("brand");
        assert_eq!(brand.status(), StatusCode::OK);
        assert_eq!(
            brand
                .headers()
                .get(header::CACHE_CONTROL)
                .and_then(|v| v.to_str().ok()),
            Some("public, max-age=31536000, immutable")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn hashed_assets_prefer_br_then_gzip_then_identity() {
        let dir = temp_dist();
        std::fs::create_dir_all(dir.join("assets")).unwrap();
        let asset = dir.join("assets/main-B3ZkIRo1.js");
        std::fs::write(&asset, "console.log(1)").unwrap();
        std::fs::write(format!("{}.br", asset.display()), b"br-js").unwrap();
        std::fs::write(format!("{}.gz", asset.display()), b"gz-js").unwrap();

        let mut br_headers = HeaderMap::new();
        br_headers.insert(
            header::ACCEPT_ENCODING,
            HeaderValue::from_static("br, gzip"),
        );
        let br = serve(&dir, "/assets/main-B3ZkIRo1.js", &br_headers)
            .await
            .expect("br");
        assert_eq!(br.status(), StatusCode::OK);
        assert_eq!(
            br.headers()
                .get(header::CACHE_CONTROL)
                .and_then(|v| v.to_str().ok()),
            Some("public, max-age=31536000, immutable")
        );
        assert_eq!(
            br.headers()
                .get(header::CONTENT_ENCODING)
                .and_then(|v| v.to_str().ok()),
            Some("br")
        );
        assert_eq!(
            br.headers()
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok()),
            Some("text/javascript; charset=utf-8")
        );
        assert_eq!(
            br.headers().get(header::VARY).and_then(|v| v.to_str().ok()),
            Some("Accept-Encoding")
        );

        let mut gzip_headers = HeaderMap::new();
        gzip_headers.insert(header::ACCEPT_ENCODING, HeaderValue::from_static("gzip"));
        let gz = serve(&dir, "/assets/main-B3ZkIRo1.js", &gzip_headers)
            .await
            .expect("gzip");
        assert_eq!(
            gz.headers()
                .get(header::CONTENT_ENCODING)
                .and_then(|v| v.to_str().ok()),
            Some("gzip")
        );
        assert_eq!(
            gz.headers().get(header::VARY).and_then(|v| v.to_str().ok()),
            Some("Accept-Encoding")
        );

        let identity = serve(&dir, "/assets/main-B3ZkIRo1.js", &HeaderMap::new())
            .await
            .expect("identity");
        assert!(identity.headers().get(header::CONTENT_ENCODING).is_none());
        assert_eq!(
            identity
                .headers()
                .get(header::VARY)
                .and_then(|v| v.to_str().ok()),
            Some("Accept-Encoding")
        );
        assert_eq!(
            identity
                .headers()
                .get(header::CACHE_CONTROL)
                .and_then(|v| v.to_str().ok()),
            Some("public, max-age=31536000, immutable")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn spa_fallback_keeps_no_cache_csp_and_vary_when_compressed() {
        let dir = temp_dist();
        std::fs::write(dir.join("index.html"), "<!doctype html><title>spa</title>").unwrap();
        std::fs::write(dir.join("index.html.br"), b"br-spa").unwrap();

        let mut headers = HeaderMap::new();
        headers.insert(header::ACCEPT_ENCODING, HeaderValue::from_static("br"));
        let res = serve(&dir, "/vuelo-5", &headers).await.expect("spa");
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(
            res.headers()
                .get(header::CACHE_CONTROL)
                .and_then(|v| v.to_str().ok()),
            Some("no-cache")
        );
        assert_eq!(
            res.headers()
                .get(header::CONTENT_SECURITY_POLICY)
                .and_then(|v| v.to_str().ok()),
            Some(HTML_GLOBE_CSP)
        );
        assert_eq!(
            res.headers()
                .get(header::CONTENT_ENCODING)
                .and_then(|v| v.to_str().ok()),
            Some("br")
        );
        assert_eq!(
            res.headers()
                .get(header::VARY)
                .and_then(|v| v.to_str().ok()),
            Some("Accept-Encoding")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

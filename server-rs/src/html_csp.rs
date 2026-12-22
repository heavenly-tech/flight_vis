//! Per-page HTML Content-Security-Policy (strict, map, globe). Keep in sync with
//! `scripts/html-csp-routes.mjs` and Playwright `e2e/csp-constants.ts`.

/// Strict policy (auth, admin, club forms). Matches `server-rs/csp/html-strict.csp`.
pub const HTML_STRICT_CSP: &str =
    include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/csp/html-strict.csp"));

/// 2D tile-map policy (strict + ArcGIS imagery `img-src`). Matches `server-rs/csp/html-map.csp`.
pub const HTML_MAP_CSP: &str =
    include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/csp/html-map.csp"));

/// Globe / map viewer policy. Matches `server-rs/csp/html-globe.csp`.
pub const HTML_GLOBE_CSP: &str =
    include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/csp/html-globe.csp"));

/// Token- or secret-bearing HTML (magic links, share URLs, QR). Do not leak path/query via Referer.
pub const SENSITIVE_REFERRER_POLICY: &str = "no-referrer";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HtmlCspKind {
    Strict,
    Map,
    Globe,
}

/// Every HTML response path that sets CSP. Paths are normalized (`/login`, `/foo.html`).
///
/// Dynamic handlers (e.g. `/s/{token}`, `/c/{slug}/registro`) use the same policy as their
/// dist template row (`share-flight.html`, `club-register.html`, …).
///
/// Unknown `dist/*.html` files without a table row return HTTP 500 from static file serving (fail closed).
pub const HTML_CSP_ROUTE_TABLE: &[(&str, HtmlCspKind)] = &[
    // Globe: Cesium viewer (main SPA, shared flight view, mobile 3D embed)
    ("/index.html", HtmlCspKind::Globe),
    ("/home.html", HtmlCspKind::Globe),
    ("/__spa_index__", HtmlCspKind::Globe),
    ("/share-flight.html", HtmlCspKind::Globe),
    ("/embed/3d", HtmlCspKind::Globe),
    ("/embed-3d.html", HtmlCspKind::Globe),
    // Map: 2D ArcGIS tile-map pages + unified club-admin SPA shell (may show live map without reload)
    ("/club-admin-map.html", HtmlCspKind::Map),
    ("/club-admin-types.html", HtmlCspKind::Map),
    ("/club-admin-tails.html", HtmlCspKind::Map),
    ("/club-admin-pilots.html", HtmlCspKind::Map),
    ("/club-admin-checkouts.html", HtmlCspKind::Map),
    ("/club-admin-requests.html", HtmlCspKind::Map),
    ("/club-admin-checkin-qr.html", HtmlCspKind::Map),
    ("/club-admin-settings.html", HtmlCspKind::Map),
    ("/club-admin-kiosk.html", HtmlCspKind::Map),
    ("/public-map.html", HtmlCspKind::Map),
    ("/club-screen.html", HtmlCspKind::Globe),
    // Strict: auth, account, club registration, QR / check-in, e2e fixtures
    ("/login", HtmlCspKind::Strict),
    ("/login.html", HtmlCspKind::Strict),
    ("/login-legacy.html", HtmlCspKind::Strict),
    ("/signup", HtmlCspKind::Strict),
    ("/signup.html", HtmlCspKind::Strict),
    ("/account-clubs.html", HtmlCspKind::Strict),
    ("/account.html", HtmlCspKind::Strict),
    ("/api/account/auth/magic", HtmlCspKind::Strict),
    ("/api/club/auth/magic", HtmlCspKind::Strict),
    ("/auth/web/magic", HtmlCspKind::Strict),
    ("/auth/web/club-magic", HtmlCspKind::Strict),
    ("/auth/web/password-reset", HtmlCspKind::Strict),
    ("/recuperar", HtmlCspKind::Strict),
    ("/app.html", HtmlCspKind::Strict),
    ("/club-pilot.html", HtmlCspKind::Strict),
    ("/club-flight.html", HtmlCspKind::Strict),
    ("/club-register.html", HtmlCspKind::Strict),
    ("/club-signup.html", HtmlCspKind::Strict),
    ("/club-suspended.html", HtmlCspKind::Strict),
    ("/club-map.html", HtmlCspKind::Strict),
    ("/e2e-live.html", HtmlCspKind::Strict),
    ("/club-checkin-landing.html", HtmlCspKind::Strict),
    ("/club-checkin-expired.html", HtmlCspKind::Strict),
];

/// Built `dist` HTML entrypoint filenames (must each have a `/name.html` row above).
#[allow(dead_code)] // covered by `every_dist_html_file_has_route_entry` unit test
pub const DIST_HTML_FILES: &[&str] = &[
    "index.html",
    "login.html",
    "login-legacy.html",
    "account-clubs.html",
    "home.html",
    "account.html",
    "app.html",
    "club-pilot.html",
    "club-flight.html",
    "signup.html",
    "club-map.html",
    "public-map.html",
    "club-register.html",
    "club-signup.html",
    "club-suspended.html",
    "club-screen.html",
    "club-admin-types.html",
    "club-admin-tails.html",
    "club-admin-pilots.html",
    "club-admin-checkouts.html",
    "club-admin-checkin-qr.html",
    "club-admin-settings.html",
    "club-admin-kiosk.html",
    "club-admin-map.html",
    "club-admin-requests.html",
    "club-checkin-landing.html",
    "club-checkin-expired.html",
    "share-flight.html",
    "embed-3d.html",
    "e2e-live.html",
];

/// Strict CSP with a one-off inline `script` nonce (magic-link confirm pages).
/// Adds one script nonce. Confirm pages do not use it; keep it for a page that must run a script.
#[allow(dead_code)]
pub fn strict_csp_with_script_nonce(nonce: &str) -> String {
    HTML_STRICT_CSP.replace(
        "script-src 'self'",
        &format!("script-src 'self' 'nonce-{nonce}'"),
    )
}

pub fn csp_string(kind: HtmlCspKind) -> &'static str {
    match kind {
        HtmlCspKind::Strict => HTML_STRICT_CSP,
        HtmlCspKind::Map => HTML_MAP_CSP,
        HtmlCspKind::Globe => HTML_GLOBE_CSP,
    }
}

fn normalize_path(path: &str) -> String {
    let path_only = path.split('?').next().unwrap_or(path).trim();
    if path_only.is_empty() {
        return "/".to_string();
    }
    if path_only.starts_with('/') {
        path_only.to_string()
    } else {
        format!("/{path_only}")
    }
}

pub fn policy_for_route(path: &str) -> Option<HtmlCspKind> {
    let norm = normalize_path(path);
    HTML_CSP_ROUTE_TABLE
        .iter()
        .find(|(route, _)| *route == norm.as_str())
        .map(|(_, k)| *k)
}

/// CSP for a file under `dist/` (e.g. `login.html` or `assets/../login.html` guard — basename only).
pub fn csp_for_dist_relative(relative: &str) -> Result<&'static str, ()> {
    let base = relative
        .split('/')
        .next_back()
        .filter(|s| !s.is_empty())
        .ok_or(())?;
    if !base.ends_with(".html") {
        return Err(());
    }
    let route = format!("/{base}");
    let kind = policy_for_route(&route).ok_or(())?;
    Ok(csp_string(kind))
}

pub fn csp_for_spa_fallback() -> &'static str {
    csp_string(policy_for_route("/__spa_index__").expect("__spa_index__ in HTML_CSP_ROUTE_TABLE"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAIN_D4281D3_STRICT: &str = "default-src 'self'; img-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; worker-src 'self'; media-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'";

    #[test]
    fn html_strict_matches_main_d4281d3() {
        assert_eq!(HTML_STRICT_CSP.trim(), MAIN_D4281D3_STRICT);
    }

    #[test]
    fn script_nonce_does_not_open_unsafe_inline() {
        let csp = strict_csp_with_script_nonce("abc");
        assert!(csp.contains("script-src 'self' 'nonce-abc'"));
        assert!(!csp.contains("script-src 'self' 'unsafe-inline'"));
    }

    #[test]
    fn globe_policy_has_wasm_and_arcgis() {
        assert!(HTML_GLOBE_CSP.contains("'wasm-unsafe-eval'"));
        assert!(HTML_GLOBE_CSP.contains("https://services.arcgisonline.com"));
        assert!(HTML_GLOBE_CSP.contains("https://elevation3d.arcgis.com"));
    }

    /// Cesium UrlTemplateImageryProvider fetches Esri tiles via XHR/fetch (connect-src), not only <img>.
    #[test]
    fn globe_policy_connect_and_img_allow_esri_imagery() {
        assert!(
            HTML_GLOBE_CSP.contains("connect-src 'self' https://services.arcgisonline.com"),
            "Cesium imagery needs connect-src to services.arcgisonline.com"
        );
        assert!(
            HTML_GLOBE_CSP.contains("img-src 'self' https://services.arcgisonline.com"),
            "2D kiosk <img data-tile> needs img-src"
        );
        assert!(
            HTML_GLOBE_CSP.contains("worker-src 'self' blob:"),
            "Cesium workers need blob:"
        );
    }

    #[test]
    fn strict_policy_has_no_wasm_or_third_party_hosts() {
        assert!(!HTML_STRICT_CSP.contains("wasm-unsafe-eval"));
        assert!(!HTML_STRICT_CSP.contains("https://"));
        assert!(!HTML_STRICT_CSP.contains("blob:"));
    }

    #[test]
    fn map_policy_equals_strict_except_arcgis_img_src() {
        assert!(!HTML_MAP_CSP.ends_with('\n') && !HTML_MAP_CSP.ends_with('\r'));
        let strict_dirs: Vec<&str> = HTML_STRICT_CSP.split(';').map(str::trim).collect();
        let map_dirs: Vec<&str> = HTML_MAP_CSP.split(';').map(str::trim).collect();
        assert_eq!(strict_dirs.len(), map_dirs.len());

        let mut img_src_seen = 0usize;
        for (strict_dir, map_dir) in strict_dirs.iter().zip(map_dirs.iter()) {
            if let Some(rest) = map_dir.strip_prefix("img-src ") {
                img_src_seen += 1;
                assert_eq!(*strict_dir, "img-src 'self'");
                assert_eq!(rest, "'self' https://services.arcgisonline.com");
            } else {
                assert_eq!(map_dir, strict_dir, "non-img-src directive diverged");
                assert!(
                    !map_dir.contains("arcgisonline") && !map_dir.contains("https://"),
                    "unexpected host in non-img-src directive: {map_dir}"
                );
            }
        }
        assert_eq!(img_src_seen, 1, "map CSP must have exactly one img-src");
        assert_eq!(
            HTML_MAP_CSP.matches("arcgisonline").count(),
            1,
            "arcgisonline must appear only in img-src"
        );
        assert_eq!(
            HTML_MAP_CSP.replacen(
                "img-src 'self' https://services.arcgisonline.com",
                "img-src 'self'",
                1
            ),
            HTML_STRICT_CSP
        );
        assert!(!HTML_MAP_CSP.contains("wasm-unsafe-eval"));
        assert!(!HTML_MAP_CSP.contains("blob:"));
        assert!(!HTML_MAP_CSP.contains("elevation3d.arcgis.com"));
        assert!(!HTML_MAP_CSP.contains("connect-src"));
        assert!(HTML_MAP_CSP.contains("worker-src 'self'"));
        assert!(HTML_MAP_CSP.contains("media-src 'self'"));
    }

    #[test]
    fn every_dist_html_file_has_route_entry() {
        for file in DIST_HTML_FILES {
            let route = format!("/{file}");
            assert!(
                policy_for_route(&route).is_some(),
                "missing route table entry for {route}"
            );
        }
    }

    #[test]
    fn route_table_has_no_duplicate_paths() {
        let mut seen = std::collections::HashSet::new();
        for (path, _) in HTML_CSP_ROUTE_TABLE {
            assert!(seen.insert(*path), "duplicate CSP route {path}");
        }
    }

    #[test]
    fn login_and_account_pages_are_strict() {
        for path in [
            "/login",
            "/login.html",
            "/login-legacy.html",
            "/signup",
            "/signup.html",
            "/account-clubs.html",
            "/account.html",
            "/api/account/auth/magic",
            "/api/club/auth/magic",
            "/auth/web/magic",
            "/auth/web/club-magic",
            "/auth/web/password-reset",
            "/recuperar",
            "/club-map.html",
            "/e2e-live.html",
        ] {
            assert_eq!(
                policy_for_route(path),
                Some(HtmlCspKind::Strict),
                "{path} must remain Strict"
            );
        }
    }

    #[test]
    fn globe_pages_use_globe_policy() {
        for path in [
            "/index.html",
            "/share-flight.html",
            "/__spa_index__",
            "/embed/3d",
            "/embed-3d.html",
            "/club-screen.html",
        ] {
            assert_eq!(policy_for_route(path), Some(HtmlCspKind::Globe));
        }
        assert_eq!(csp_for_dist_relative("embed-3d.html"), Ok(HTML_GLOBE_CSP));
    }

    #[test]
    fn tile_map_and_club_admin_spa_use_map_policy() {
        let expected_map = [
            "/club-admin-map.html",
            "/club-admin-types.html",
            "/club-admin-tails.html",
            "/club-admin-pilots.html",
            "/club-admin-checkouts.html",
            "/club-admin-requests.html",
            "/club-admin-checkin-qr.html",
            "/club-admin-settings.html",
            "/club-admin-kiosk.html",
            "/public-map.html",
        ];
        for path in expected_map {
            assert_eq!(
                policy_for_route(path),
                Some(HtmlCspKind::Map),
                "{path} must use Map policy"
            );
            assert_eq!(csp_string(HtmlCspKind::Map), HTML_MAP_CSP);
        }
        let mut actual_map: Vec<&str> = HTML_CSP_ROUTE_TABLE
            .iter()
            .filter_map(|(path, kind)| (*kind == HtmlCspKind::Map).then_some(*path))
            .collect();
        actual_map.sort();
        let mut expected_sorted = expected_map.to_vec();
        expected_sorted.sort();
        assert_eq!(actual_map, expected_sorted);
    }

    #[test]
    fn vite_lists_every_dist_html_file() {
        let vite = std::fs::read_to_string("../vite.config.ts").expect("vite.config.ts");
        for file in DIST_HTML_FILES {
            assert!(vite.contains(file), "{file} missing from vite build inputs");
        }
    }

    #[test]
    fn every_web_source_html_file_has_route_entry() {
        let web_source_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let mut html_files: Vec<String> = std::fs::read_dir(&web_source_dir)
            .expect("read web source dir")
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".html"))
            .collect();
        html_files.sort();
        assert!(
            !html_files.is_empty(),
            "no HTML files found in web source dir"
        );
        for name in &html_files {
            let route = format!("/{name}");
            assert!(
                policy_for_route(&route).is_some(),
                "missing CSP route table entry for {route}"
            );
            assert!(
                DIST_HTML_FILES.contains(&name.as_str()),
                "{name} missing from DIST_HTML_FILES"
            );
        }
    }
}

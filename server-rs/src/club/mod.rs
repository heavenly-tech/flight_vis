//! Flight-club registry: pilot auth, checkouts, shared live map.
mod access_request;
mod account_routes;
mod admin_membership_routes;
pub mod android_assetlinks;
mod auth;
pub use auth::parse_fv_locale_cookie;
mod auth_routes;
pub mod checkin;
mod checkin_landing;
mod club_scope;
mod contract_routes;
pub mod csrf;
pub mod database;
mod db;
mod db_access_pg;
mod db_account;
mod db_auth_pg;
pub(crate) mod db_club_lifecycle;
pub(crate) mod db_club_slug;
mod db_devices_pg;
mod db_distress_pg;
mod db_gpx_import;
mod db_kiosk_pg;
mod db_locale;
mod db_map_pg;
mod db_memberships_admin;
mod db_push_pg;
mod db_shares_pg;
mod dem;
pub mod demo_library;
mod device_tokens_import;
mod distress_feed;
mod distress_routes;
mod distress_text;
mod emergency_numbers;
mod geo;
mod geotiff;
mod gpx_import_routes;
pub(crate) use gpx_import_routes::GpxImportInflight;
mod gpx_parse;
mod gpx_track;
mod kiosk_qr;
pub mod library_globe;
pub mod magic_web;
pub mod mail;
mod mail_suppress;
mod map;
mod map_filter;
mod membership_status;
mod password_reset;
pub(crate) mod pilot_live_trails;
mod qr;
mod routes;
mod share_routes;
mod signup_routes;
pub(crate) mod slug;
pub(crate) mod slug_admin;
pub(crate) mod slug_redirect;
pub(crate) mod sse_limit;
pub(crate) mod superadmin;
mod superadmin_routes;
pub(crate) mod trail;
mod visibility;
pub mod web_push;

#[cfg(test)]
mod account_integration_tests;
#[cfg(test)]
mod account_security_followup_tests;
#[cfg(test)]
mod account_takeover_tests;
#[cfg(test)]
mod admin_membership_http_tests;
#[cfg(test)]
mod admin_membership_integration_tests;
#[cfg(test)]
mod api_tests;
#[cfg(test)]
mod club_security_tests;
#[cfg(test)]
mod club_signup_tests;
#[cfg(test)]
mod club_slug_rename_tests;
#[cfg(test)]
mod clubless_e2_tests;
#[cfg(test)]
mod clubless_tests;
#[cfg(test)]
mod cross_site_csrf_tests;
#[cfg(test)]
mod delete_club_tests;
#[cfg(test)]
mod demo_library_tests;
#[cfg(test)]
mod distress_tests;
#[cfg(test)]
mod gpx_import_tests;
#[cfg(test)]
mod kiosk_account_session_tests;
#[cfg(test)]
mod live_trail_tests;
#[cfg(test)]
mod load_test;
#[cfg(test)]
mod magic_link_two_tests;
#[cfg(test)]
mod own_live_api_tests;
#[cfg(test)]
mod password_reset_tests;
#[cfg(test)]
mod pilot_live_trails_tests;
#[cfg(test)]
mod public_live_trails_tests;
#[cfg(test)]
mod public_map_tests;
#[cfg(test)]
mod public_visibility_gate_tests;
#[cfg(test)]
mod review53_followup_tests;

pub use auth::parse_account_session_cookie;
pub use auth::parse_session_cookie;
pub use contract_routes::router as contract_router;
pub(crate) use db::AppendOpenFlightError;
pub use db::{now_ms, ClubDb};
pub(crate) use dem::log_missing_dem_once;
pub(crate) use routes::{
    club_flight_stream, club_screen_html_gate, session_pilot, sliding_session_renewal,
    visible_flight_fixes,
};
pub use routes::{patch_club_flight_by_id, post_club_flight_start, router};

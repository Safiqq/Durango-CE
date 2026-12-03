use std::collections::{HashMap, VecDeque};
use std::net::{IpAddr, SocketAddr};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};

use axum::body::Bytes;
use axum::extract::{ConnectInfo, DefaultBodyLimit, OriginalUri, Path as AxumPath, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::db::{CaServerRegistrationRecord, CharacterRecord};
use crate::state::{DirectoryServerEntry, ServerConfig, ServerRole, ServerState};
use crate::terrain::DEFAULT_TERRAIN_ID;

pub const HTTP_MAX_BODY_BYTES: usize = 64 * 1024;
const RATE_WINDOW_SECS: f64 = 60.0;
const AUTH_RATE_LIMIT_PER_MIN: usize = 30;
const DIRECTORY_RATE_LIMIT_PER_MIN: usize = 30;
const ADMIN_RATE_LIMIT_PER_MIN: usize = 120;
const MAX_SESSIONS_PER_ACCOUNT: usize = 8;
const MAX_TOTAL_SESSIONS: usize = 4096;
const MAX_MULTIPART_PARTS: usize = 32;

#[derive(Default)]
struct SlidingRateLimiter {
    buckets: Mutex<HashMap<String, VecDeque<f64>>>,
}

impl SlidingRateLimiter {
    fn check_and_record(&self, key: &str, now: f64, window_secs: f64, limit: usize) -> bool {
        let mut map = self.buckets.lock().unwrap_or_else(|e| e.into_inner());
        if map.len() >= 4096 && !map.contains_key(key) {
            map.retain(|_, q| q.back().is_some_and(|&ts| now - ts <= window_secs));
            if map.len() >= 4096 {
                let mut oldest: Vec<(String, f64)> = map
                    .iter()
                    .map(|(k, q)| (k.clone(), q.back().copied().unwrap_or(0.0)))
                    .collect();
                oldest.sort_by(|a, b| a.1.total_cmp(&b.1));
                for (k, _) in oldest.into_iter().take(512) {
                    map.remove(&k);
                }
            }
        }
        let q = map.entry(key.to_string()).or_default();
        while let Some(&front) = q.front() {
            if now - front > window_secs || front > now + 5.0 {
                q.pop_front();
            } else {
                break;
            }
        }
        if q.len() >= limit {
            return false;
        }
        q.push_back(now);
        true
    }
}

async fn rate_limit_layer(
    limiter: Arc<SlidingRateLimiter>,
    bucket: &'static str,
    limit: usize,
    req: axum::http::Request<axum::body::Body>,
    next: Next,
) -> Response {
    let connect_info = req.extensions().get::<ConnectInfo<SocketAddr>>().copied();
    let client_ip = extract_client_ip(connect_info, req.headers());
    let key = format!("{bucket}:{client_ip}");
    if !limiter.check_and_record(&key, ServerState::now_unix_secs(), RATE_WINDOW_SECS, limit) {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            [(header::RETRY_AFTER, "60")],
            Json(json!({ "error": "rate_limited" })),
        )
            .into_response();
    }
    next.run(req).await
}

async fn security_headers_layer(
    req: axum::http::Request<axum::body::Body>,
    next: Next,
) -> Response {
    let path = req.uri().path().to_string();
    let mut resp = next.run(req).await;
    let h = resp.headers_mut();
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    h.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    h.insert(
        header::HeaderName::from_static("referrer-policy"),
        HeaderValue::from_static("no-referrer"),
    );
    if path.starts_with("/admin")
        || path == "/accounts"
        || path == "/sessions"
        || path.starts_with("/p/")
    {
        h.insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-store"),
        );
    }
    resp
}

#[derive(Clone)]
struct JoinPasswordExt(String);

async fn inject_path_password(
    OriginalUri(orig): OriginalUri,
    mut req: axum::http::Request<axum::body::Body>,
    next: Next,
) -> Response {
    if let Some(rest) = orig.path().strip_prefix("/p/") {
        if let Some((raw_pw, _)) = rest.split_once('/') {
            let decoded = percent_decode(raw_pw, false);
            if !decoded.is_empty() {
                req.extensions_mut().insert(JoinPasswordExt(decoded));
            }
        }
    }
    next.run(req).await
}

fn build_game_routes(auth_limiter: Arc<SlidingRateLimiter>) -> Router<ServerState> {
    let acct_lim = auth_limiter.clone();
    let sess_lim = auth_limiter;
    Router::new()
        .route("/servers.json", get(get_servers_json))
        .route("/status", get(get_status))
        .route("/health", get(get_health))
        .route("/knock", get(get_knock))
        .route("/notice", get(get_notice))
        .route("/events/calendar", get(get_events_calendar))
        .route("/season/pass", get(get_season_pass).post(get_season_pass))
        .route("/season/claim", get(post_season_claim).post(post_season_claim))
        .route("/cs/answer", get(get_cs_answer))
        .route("/live/:platform/Info.5.2.1.json", get(get_bundle_info))
        .route(
            "/accounts",
            post(post_accounts).route_layer(middleware::from_fn(move |req, next| {
                rate_limit_layer(acct_lim.clone(), "auth", AUTH_RATE_LIMIT_PER_MIN, req, next)
            })),
        )
        .route(
            "/sessions",
            post(post_sessions).route_layer(middleware::from_fn(move |req, next| {
                rate_limit_layer(sess_lim.clone(), "auth", AUTH_RATE_LIMIT_PER_MIN, req, next)
            })),
        )
        .route("/players", get(get_players_search).post(post_players))
        .route("/players/:entity_id", get(get_player_info).delete(delete_player))
        .route(
            "/players/:entity_id/cancel_player_deletion",
            post(cancel_player_deletion),
        )
        .route("/admission", get(get_admission))
        .route("/entry", get(get_entry))
        .route("/regions/:region_id/pinboard", get(get_region_pinboard))
        .route("/assets/*path", get(get_asset_file))
        .route("/terrains/*path", get(get_terrain_route))
}

pub fn build_http_router(state: ServerState) -> Router {
    let limiter = Arc::new(SlidingRateLimiter::default());
    let role = state.config.role;

    let dir_limiter = limiter.clone();
    #[cfg(feature = "ca")]
    let directory_routes = Router::new()
        .route("/api/attestation", get(get_api_attestation))
        .route("/directory", get(get_directory_html))
        .route("/api/directory/servers", get(get_directory_servers))
        .route("/api/directory/challenge", get(get_directory_challenge))
        .route(
            "/api/directory/heartbeat",
            post(post_directory_heartbeat).delete(delete_directory_heartbeat),
        )
        .route("/api/ca/register", post(post_ca_register))
        .route("/api/ca/status", get(get_ca_status))
        .route("/api/ca/market-index", post(post_ca_market_index))
        .route("/api/market-index", get(get_market_index))
        .layer(middleware::from_fn(move |req, next| {
            rate_limit_layer(dir_limiter.clone(), "dir", DIRECTORY_RATE_LIMIT_PER_MIN, req, next)
        }));
    #[cfg(not(feature = "ca"))]
    let directory_routes = Router::new()
        .route("/api/attestation", get(get_api_attestation))
        .layer(middleware::from_fn(move |req, next| {
            rate_limit_layer(dir_limiter.clone(), "dir", DIRECTORY_RATE_LIMIT_PER_MIN, req, next)
        }));

    let admin_limiter = limiter.clone();
    let admin_state = state.clone();
    let admin_routes = Router::new()
        .route("/metrics", get(get_prometheus_metrics))
        .route("/admin", get(get_admin_html))
        .route("/admin/snapshot", get(admin_snapshot))
        .route("/admin/players", get(admin_list_players))
        .route("/admin/logs", get(admin_list_logs))
        .route("/admin/logs/export", get(admin_export_logs))
        .route("/admin/bans", get(admin_list_bans).post(admin_add_ban))
        .route("/admin/bans/:id", delete(admin_delete_ban))
        .route("/admin/kick", post(admin_kick_player))
        .route("/admin/config", get(admin_get_config).post(admin_update_config))
        .route(
            "/admin/directory/:server_id",
            delete(admin_remove_directory_server),
        )
        .route("/admin/ca/requests", get(admin_list_ca_requests))
        .route(
            "/admin/ca/requests/:server_id/approve",
            post(admin_approve_ca_request),
        )
        .route(
            "/admin/ca/requests/:server_id/reject",
            post(admin_reject_ca_request),
        )
        .route("/admin/bots", get(admin_list_bots))
        .route("/admin/bots/spawn", post(admin_spawn_bot))
        .route("/admin/bots/:id/respawn", post(admin_respawn_bot))
        .route("/admin/bots/:id/despawn", post(admin_despawn_bot))
        .layer(middleware::from_fn(move |req, next| {
            rate_limit_layer(
                admin_limiter.clone(),
                "admin",
                ADMIN_RATE_LIMIT_PER_MIN,
                req,
                next,
            )
        }))
        .layer(middleware::from_fn_with_state(admin_state, admin_cors_layer));

    let base_router = if role == ServerRole::CaOnly {
        Router::new()
            .route("/servers.json", get(get_servers_json))
            .route("/status", get(get_status))
            .route("/health", get(get_health))
    } else {
        let game_routes = build_game_routes(limiter.clone());
        let pw_prefixed = build_game_routes(limiter)
            .route_layer(middleware::from_fn(inject_path_password));
        Router::new()
            .merge(game_routes)
            .nest("/p/:join_pw", pw_prefixed)
    };

    base_router
        // Community Server Directory (Source of Truth), CA Registration & Attestation
        .merge(directory_routes)
        .merge(admin_routes)
        .layer(DefaultBodyLimit::max(HTTP_MAX_BODY_BYTES))
        .layer(middleware::from_fn(security_headers_layer))
        .with_state(state)
}

fn is_loopback_bind(bind_addr: &str) -> bool {
    let trimmed = bind_addr.trim();
    if let Ok(sa) = trimmed.parse::<SocketAddr>() {
        return sa.ip().to_canonical().is_loopback();
    }
    let host = host_without_port(trimmed);
    let inner = host.trim_start_matches('[').trim_end_matches(']');
    if inner.eq_ignore_ascii_case("localhost") {
        return true;
    }
    inner
        .parse::<IpAddr>()
        .is_ok_and(|ip| ip.to_canonical().is_loopback())
}

fn allowed_admin_origin(headers: &HeaderMap, config: &ServerConfig) -> Option<HeaderValue> {
    let origin = headers.get(header::ORIGIN)?.to_str().ok()?.trim();
    if origin.is_empty() || origin.len() > 256 || origin.chars().any(char::is_control) {
        return None;
    }
    if let Ok(configured) = std::env::var("DURANGO_ADMIN_CORS_ORIGIN") {
        let cfg = configured.trim();
        if !cfg.is_empty() && origin.eq_ignore_ascii_case(cfg) {
            return HeaderValue::from_str(origin).ok();
        }
    }
    let after_scheme = origin
        .strip_prefix("http://")
        .or_else(|| origin.strip_prefix("https://"))?;
    if after_scheme.contains('@') || after_scheme.contains('?') || after_scheme.contains('#') {
        return None;
    }
    let host_port = after_scheme.split('/').next()?;
    let origin_host = if host_port.starts_with('[') {
        let end = host_port.find(']')?;
        &host_port[..=end]
    } else {
        host_port.split(':').next().unwrap_or("")
    };
    let origin_is_loopback = origin_host.eq_ignore_ascii_case("[::1]")
        || origin_host.eq_ignore_ascii_case("127.0.0.1")
        || origin_host.eq_ignore_ascii_case("localhost");
    if origin_is_loopback && is_loopback_bind(&config.http_bind) {
        return HeaderValue::from_str(origin).ok();
    }
    let pub_host = config.public_host.trim();
    if !pub_host.is_empty()
        && pub_host != "0.0.0.0"
        && pub_host != "::"
        && origin_host.eq_ignore_ascii_case(pub_host)
    {
        return HeaderValue::from_str(origin).ok();
    }
    None
}

async fn admin_cors_layer(
    State(state): State<ServerState>,
    req: axum::http::Request<axum::body::Body>,
    next: Next,
) -> Response {
    let allowed = allowed_admin_origin(req.headers(), &state.config);
    if req.method() == axum::http::Method::OPTIONS {
        let mut resp = if allowed.is_some() {
            StatusCode::NO_CONTENT.into_response()
        } else {
            StatusCode::FORBIDDEN.into_response()
        };
        let h = resp.headers_mut();
        h.insert(header::VARY, HeaderValue::from_static("Origin"));
        if let Some(origin) = allowed {
            h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin);
            h.insert(
                header::ACCESS_CONTROL_ALLOW_METHODS,
                HeaderValue::from_static("GET, POST, DELETE, OPTIONS"),
            );
            h.insert(
                header::ACCESS_CONTROL_ALLOW_HEADERS,
                HeaderValue::from_static("Content-Type, X-Admin-Token, Authorization"),
            );
        }
        return resp;
    }
    let mut resp = next.run(req).await;
    let h = resp.headers_mut();
    h.insert(header::VARY, HeaderValue::from_static("Origin"));
    if let Some(origin) = allowed {
        h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin);
        h.insert(
            header::ACCESS_CONTROL_ALLOW_METHODS,
            HeaderValue::from_static("GET, POST, DELETE, OPTIONS"),
        );
        h.insert(
            header::ACCESS_CONTROL_ALLOW_HEADERS,
            HeaderValue::from_static("Content-Type, X-Admin-Token, Authorization"),
        );
    }
    resp
}

fn extract_client_ip(
    connect_info: Option<ConnectInfo<SocketAddr>>,
    headers: &HeaderMap,
) -> String {
    if let Some(ConnectInfo(addr)) = connect_info {
        return addr.ip().to_string();
    }
    if let Some(xff) = headers
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.split(',').next())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return xff.to_string();
    }
    "127.0.0.1".to_string()
}

fn extract_join_password<'a>(
    headers: &'a HeaderMap,
    form: Option<&'a HashMap<String, String>>,
    ext_pw: Option<&'a JoinPasswordExt>,
) -> Option<&'a str> {
    if let Some(s) = ext_pw
        .map(|e| e.0.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(s);
    }
    if let Some(h) = headers
        .get("x-durango-join-password")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(h);
    }
    form.and_then(|m| {
        m.get("join_password")
            .or_else(|| m.get("password"))
            .map(String::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    })
}

fn login_gate_denied(message: &str) -> Response {
    (
        StatusCode::FORBIDDEN,
        Json(json!({
            "error": {
                "code": "web_login_required",
                "message": message
            }
        })),
    )
        .into_response()
}

#[allow(clippy::too_many_arguments)]
fn check_access_gate(
    state: &ServerState,
    headers: &HeaderMap,
    form: Option<&HashMap<String, String>>,
    ext_pw: Option<&JoinPasswordExt>,
    owner_key: Option<&str>,
    entity_id: Option<&str>,
    name: Option<&str>,
    client_ip: &str,
    session_already_unlocked: bool,
) -> Result<(), Response> {
    let now = ServerState::now_unix_secs();
    if let Some(ban) = state
        .db
        .check_ban(owner_key, entity_id, name, Some(client_ip), now)
    {
        let msg = if ban.reason.is_empty() {
            "You are banned from this community server.".to_string()
        } else {
            format!("You are banned from this server: {}", ban.reason)
        };
        tracing::warn!(
            %client_ip,
            ?owner_key,
            ban_type = %ban.ban_type,
            reason = %ban.reason,
            "HTTP access denied: banned"
        );
        state.db.log_audit(
            now,
            "MODERATION",
            owner_key.map(crate::state::format_account_tag).as_deref().unwrap_or("unknown"),
            client_ip,
            "",
            &format!("Blocked banned login ({}): {}", ban.ban_type, ban.reason),
        );
        return Err(login_gate_denied(&msg));
    }

    if let Some(expected_pw) = state.effective_join_password() {
        if !session_already_unlocked {
            let provided = extract_join_password(headers, form, ext_pw);
            let ok = provided
                .map(str::trim)
                .is_some_and(|p| crate::attestation::ct_eq_str(p, &expected_pw));
            if !ok {
                state.db.log_audit(
                    now,
                    "AUTH",
                    owner_key.map(crate::state::format_account_tag).as_deref().unwrap_or("unknown"),
                    client_ip,
                    "",
                    "Rejected login: missing or invalid server join password",
                );
                return Err(login_gate_denied(
                    "This server requires a join password. Enter it in the Durango-CE password prompt or connect via /p/<password>.",
                ));
            }
        }
    }
    Ok(())
}

fn verify_admin_request(
    state: &ServerState,
    connect_info: Option<ConnectInfo<SocketAddr>>,
    headers: &HeaderMap,
) -> Result<(), Response> {
    let client_ip = extract_client_ip(connect_info, headers);
    let Some(expected) = state
        .config
        .admin_token
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        // Without DURANGO_ADMIN_TOKEN, fail closed if bound non-locally, if accessed non-locally,
        // or if any reverse-proxy forwarding header is present.
        let has_proxy_hdr = headers.contains_key("x-forwarded-for")
            || headers.contains_key("forwarded")
            || headers.contains_key("x-real-ip")
            || headers.contains_key("cf-connecting-ip")
            || headers.contains_key("true-client-ip");
        let is_loopback = client_ip
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.to_canonical().is_loopback());
        if is_loopback_bind(&state.config.http_bind) && !has_proxy_hdr && is_loopback {
            return Ok(());
        }
        return Err((
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "admin_token_not_configured" })),
        )
            .into_response());
    };

    let provided = headers
        .get("x-admin-token")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| extract_auth_token(headers));

    if crate::attestation::ct_eq_str(provided, expected) {
        Ok(())
    } else {
        Err((
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "invalid_admin_token" })),
        )
            .into_response())
    }
}

fn format_host_port(host: &str, port: impl std::fmt::Display) -> String {
    if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

fn sanitize_host_header(raw: &str) -> Option<&str> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > 253
        || !trimmed.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':' | b'[' | b']')
        })
    {
        return None;
    }
    Some(trimmed)
}

fn root_url(headers: &HeaderMap, state: &ServerState) -> String {
    let scheme = headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.split(',').next())
        .map(str::trim)
        .filter(|s| s.eq_ignore_ascii_case("https") || s.eq_ignore_ascii_case("http"))
        .map(|s| if s.eq_ignore_ascii_case("https") { "https" } else { "http" })
        .unwrap_or("http");
    if let Some(host) = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .and_then(sanitize_host_header)
    {
        return format!("{scheme}://{host}");
    }
    let port = state
        .config
        .http_bind
        .rsplit(':')
        .next()
        .unwrap_or("8190");
    format!(
        "{scheme}://{}",
        format_host_port(&state.config.public_host, port)
    )
}

fn host_without_port(raw_host: &str) -> &str {
    let trimmed = raw_host.trim();
    if trimmed.starts_with('[') {
        if let Some(end) = trimmed.find(']') {
            return &trimmed[..=end];
        }
    }
    trimmed.split(':').next().unwrap_or(trimmed)
}

fn normalize_account_key(raw: Option<&str>) -> Option<String> {
    crate::state::canonical_account_id_from_secret(raw?)
}

fn extract_auth_token(headers: &HeaderMap) -> &str {
    let raw = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .unwrap_or("");
    let tok = if let Some(rest) = raw.strip_prefix("Bearer ").or_else(|| raw.strip_prefix("bearer ")) {
        rest.trim()
    } else if let Some(rest) = raw.strip_prefix("Token ").or_else(|| raw.strip_prefix("token ")) {
        rest.trim()
    } else {
        raw
    };
    if tok.len() > 128 || tok.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return "";
    }
    tok
}

fn parse_multipart(headers: &HeaderMap, text: &str) -> Option<HashMap<String, String>> {
    let ct_boundary = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|ct| {
            let lower = ct.to_ascii_lowercase();
            let pos = lower.find("boundary=")?;
            let rest = ct[pos + "boundary=".len()..].trim();
            let b = rest.split(';').next()?.trim().trim_matches('"');
            if b.is_empty() { None } else { Some(b.to_string()) }
        });

    let boundary = ct_boundary.or_else(|| {
        let first_line = text.lines().next()?.trim();
        if first_line.starts_with("--") && first_line.len() > 4 {
            Some(first_line[2..].to_string())
        } else {
            None
        }
    })?;

    let delim = format!("--{boundary}");
    let mut fields = HashMap::new();
    for part in text.split(&delim).take(MAX_MULTIPART_PARTS + 2) {
        let (hdr_part, val_raw) = if let Some((h, v)) = part.split_once("\r\n\r\n") {
            (h, v)
        } else if let Some((h, v)) = part.split_once("\n\n") {
            (h, v)
        } else {
            continue;
        };
        let lower_hdr = hdr_part.to_ascii_lowercase();
        let name_pos = lower_hdr.match_indices("name=\"").find_map(|(idx, _)| {
            if idx == 0
                || matches!(
                    lower_hdr.as_bytes()[idx - 1],
                    b';' | b' ' | b'\t' | b'\r' | b'\n'
                )
            {
                Some(idx)
            } else {
                None
            }
        });
        let Some(name_pos) = name_pos else {
            continue;
        };
        let start = name_pos + "name=\"".len();
        let Some(end_rel) = hdr_part[start..].find('"') else {
            continue;
        };
        let name = hdr_part[start..start + end_rel].to_string();
        let val = val_raw
            .strip_suffix("\r\n")
            .or_else(|| val_raw.strip_suffix('\n'))
            .unwrap_or(val_raw)
            .to_string();
        fields.insert(name, val);
    }
    if fields.is_empty() { None } else { Some(fields) }
}

fn parse_form_or_json(headers: &HeaderMap, body: &[u8]) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let Ok(text) = std::str::from_utf8(body) else {
        return map;
    };
    if let Some(mp) = parse_multipart(headers, text) {
        return mp;
    }
    let trimmed = text.trim();
    if trimmed.starts_with('{') {
        if let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(trimmed) {
            for (k, v) in obj {
                let s = match v {
                    Value::String(s) => s,
                    other => other.to_string(),
                };
                map.insert(k, s);
            }
            return map;
        }
    }
    for pair in trimmed.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            map.insert(percent_decode(k, true), percent_decode(v, true));
        }
    }
    map
}

fn percent_decode(input: &str, plus_as_space: bool) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' if plus_as_space => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                    out.push((hi << 4) | lo);
                    i += 3;
                } else {
                    out.push(b'%');
                    i += 1;
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

async fn get_servers_json(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    let base = root_url(&headers, &state);
    let now = ServerState::now_unix_secs();
    let live = state.list_live_directory_servers(&base, now).await;
    tracing::info!(count = live.len(), "HTTP GET /servers.json -> {base}");
    let servers: Vec<Value> = live
        .into_iter()
        .map(|s| {
            let display_name = if s.password_required && !s.name.contains("[Locked]") {
                format!("{} [Locked]", s.name)
            } else {
                s.name
            };
            json!({
                "name": display_name,
                "gateway": s.gateway,
                "region": s.region,
                "online": s.online_players,
                "max_players": s.max_players,
                "password_required": s.password_required,
                "official": s.official,
                "version": s.version
            })
        })
        .collect();
    (
        [
            (header::ACCESS_CONTROL_ALLOW_ORIGIN, "*"),
            (header::CACHE_CONTROL, "public, max-age=15"),
        ],
        Json(json!({ "servers": servers })),
    )
        .into_response()
}

async fn get_status(State(state): State<ServerState>) -> Json<Value> {
    let online = state.live_clients.read().await.len();
    let password_required = state.effective_join_password().is_some();
    tracing::info!(online, password_required, role = state.config.role.as_str(), "HTTP GET /status -> 200");
    Json(json!({
        "ok": true,
        "role": state.config.role.as_str(),
        "serves_ca": state.config.role.serves_ca(),
        "serves_game": state.config.role.serves_game(),
        "ca_auto_approve": state.config.ca_auto_approve_attested,
        "online": online,
        "max_players": state.config.max_players,
        "name": state.effective_server_name(),
        "region": state.config.region_tag,
        "password_required": password_required,
        "version": crate::state::SERVER_VERSION,
        "server_mode": state.config.server_mode
    }))
}

async fn get_health(State(state): State<ServerState>) -> Json<Value> {
    let online = state.live_clients.read().await.len();
    let sessions = state.sessions.read().await.len();
    Json(json!({
        "ok": true,
        "engine": "durango-server-rs",
        "role": state.config.role.as_str(),
        "version": env!("CARGO_PKG_VERSION"),
        "name": state.effective_server_name(),
        "players_online": online,
        "sessions": sessions,
        "password_required": state.effective_join_password().is_some(),
        "tcp_port": state.game_tcp_port
    }))
}

#[derive(Deserialize)]
struct KnockQuery {
    platform: Option<String>,
    version: Option<String>,
}

async fn get_knock(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Query(q): Query<KnockQuery>,
) -> Json<Value> {
    let platform = match q.platform.as_deref().map(|s| s.to_ascii_lowercase()).as_deref() {
        Some("android") => "android",
        Some("ios") => "ios",
        _ => "windows",
    };
    let root = root_url(&headers, &state);
    tracing::info!(platform, version = ?q.version, "HTTP GET /knock -> 200");
    Json(json!({
        "server_version": "5.2.1",
        "compatible": true,
        "download_url": "",
        "assetbundle_index_url": format!("{root}/live/{platform}/Info.5.2.1.json"),
        "assetbundle_url_root": format!("{root}/live/{platform}/"),
        "server_mode": state.config.server_mode,
        "password_required": state.effective_join_password().is_some(),
        "cheats_allowed": state.config.server_mode.eq_ignore_ascii_case("sandbox")
    }))
}

async fn get_notice(State(state): State<ServerState>) -> Json<Value> {
    let notice = state.effective_notice();
    if notice.trim().is_empty() {
        Json(json!({}))
    } else {
        Json(json!({ "notice": notice }))
    }
}

async fn get_events_calendar() -> Json<Value> {
    Json(json!({ "ok": true, "events": [] }))
}

async fn get_season_pass(_body: Bytes) -> Json<Value> {
    Json(json!({ "ok": true, "active": false, "seasons": [] }))
}

async fn post_season_claim(_body: Bytes) -> Json<Value> {
    Json(json!({ "ok": false, "reason": "no_season" }))
}

async fn get_cs_answer() -> Json<Value> {
    Json(json!({ "updated_at": Value::Null }))
}

async fn get_bundle_info(AxumPath(platform): AxumPath<String>) -> Json<Value> {
    tracing::info!(%platform, "HTTP GET /live/{platform}/Info.5.2.1.json -> 200");
    Json(json!({
        "PreloadHash": "c4408d73cff6e7ad670c0c93a2b04385",
        "PreloadCrc": "c4408d73cff6e7ad670c0c93a2b04385",
        "ItemList": [],
        "FileList": []
    }))
}

async fn post_accounts(
    State(state): State<ServerState>,
    connect_info: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
    ext_pw: Option<axum::Extension<JoinPasswordExt>>,
    body: Bytes,
) -> Response {
    let form = parse_form_or_json(&headers, &body);
    let client_ip = extract_client_ip(connect_info, &headers);
    let raw_acct = form.get("account_id").map(|s| s.trim());
    let owner_opt = normalize_account_key(raw_acct);
    if raw_acct.is_some_and(|s| !s.is_empty()) && owner_opt.is_none() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "invalid_account_key" })),
        )
            .into_response();
    }
    if let Err(resp) = check_access_gate(
        &state,
        &headers,
        Some(&form),
        ext_pw.as_ref().map(|e| &e.0),
        owner_opt.as_deref(),
        None,
        None,
        &client_ip,
        false,
    ) {
        return resp;
    }
    let Some(owner_key) = owner_opt else {
        return Json(json!({
            "players": [],
            "player_slot_count": crate::state::DEFAULT_PLAYER_SLOTS,
            "max_player_slot_count": crate::state::DEFAULT_PLAYER_SLOTS
        }))
        .into_response();
    };
    let chars = state.db.list_by_owner(&owner_key).unwrap_or_default();
    let slots = crate::state::DEFAULT_PLAYER_SLOTS.max(chars.len());
    let players: Vec<Value> = chars
        .iter()
        .map(|c| {
            json!({
                "player_level": c.level,
                "disconnected_at": c.disconnected_at,
                "player_name": c.name,
                "player_entity_id": c.entity_id,
                "deletes_at": Value::Null
            })
        })
        .collect();
    tracing::info!(
        owner = &owner_key[..owner_key.len().min(8)],
        count = players.len(),
        "HTTP POST /accounts -> 200"
    );
    Json(json!({
        "players": players,
        "player_slot_count": slots,
        "max_player_slot_count": slots,
        "account_id": owner_key,
        "discord_name": crate::state::format_account_tag(&owner_key)
    }))
    .into_response()
}

async fn post_sessions(
    State(state): State<ServerState>,
    connect_info: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
    ext_pw: Option<axum::Extension<JoinPasswordExt>>,
    body: Bytes,
) -> Response {
    let form = parse_form_or_json(&headers, &body);
    let client_ip = extract_client_ip(connect_info, &headers);
    let Some(owner_key) = normalize_account_key(form.get("account_id").map(String::as_str)) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "invalid_or_missing_account_key" })),
        )
            .into_response();
    };
    if let Err(resp) = check_access_gate(
        &state,
        &headers,
        Some(&form),
        ext_pw.as_ref().map(|e| &e.0),
        Some(&owner_key),
        None,
        None,
        &client_ip,
        false,
    ) {
        return resp;
    }
    // Bound session lifecycle: prune expired sessions, enforce total cap, and cap per-account sessions
    state.prune_stale_sessions().await;
    {
        let mut sessions = state.sessions.write().await;
        if sessions.len() >= MAX_TOTAL_SESSIONS {
            return (
                StatusCode::TOO_MANY_REQUESTS,
                Json(json!({ "error": "too_many_sessions" })),
            )
                .into_response();
        }
        let mut acct_tokens: Vec<(String, f64)> = sessions
            .iter()
            .filter(|(_, s)| s.owner_key.eq_ignore_ascii_case(&owner_key))
            .map(|(k, s)| (k.clone(), s.created_at))
            .collect();
        if acct_tokens.len() >= MAX_SESSIONS_PER_ACCOUNT {
            acct_tokens.sort_by(|a, b| a.1.total_cmp(&b.1));
            let drop_n = acct_tokens.len() - MAX_SESSIONS_PER_ACCOUNT + 1;
            for (old_tok, _) in acct_tokens.into_iter().take(drop_n) {
                sessions.remove(&old_tok);
                let _ = state.db.delete_session(&old_tok);
            }
        }
    }
    let (entity_id, token) = state.issue_session_with_auth(&owner_key, true).await;
    state.db.log_audit(
        ServerState::now_unix_secs(),
        "AUTH",
        &owner_key,
        &client_ip,
        "",
        &format!("Authenticated session (user_id={entity_id})"),
    );
    tracing::info!(
        owner = &owner_key[..owner_key.len().min(8)],
        %entity_id,
        %client_ip,
        "HTTP POST /sessions -> 200"
    );
    (
        StatusCode::OK,
        Json(json!({
            "user_id": entity_id,
            "session_token": token
        })),
    )
        .into_response()
}

#[derive(Deserialize)]
struct PlayerSearchQuery {
    name: Option<String>,
}

async fn get_players_search(
    State(state): State<ServerState>,
    Query(q): Query<PlayerSearchQuery>,
) -> Json<Value> {
    let needle = q.name.as_deref().unwrap_or("").trim();
    if needle.is_empty() {
        return Json(json!({ "players": [] }));
    }
    let found = state
        .db
        .search_characters_with_clans(needle)
        .unwrap_or_default();
    let list: Vec<Value> = found
        .into_iter()
        .map(|(ch, clan)| {
            let (clan_id, clan_name) = clan
                .map(|(cid, cname, _)| (cid, cname))
                .unwrap_or_default();
            json!({
                "entity_id": ch.entity_id,
                "freq": 0,
                "name": ch.name,
                "level": ch.level,
                "clan": { "clan_id": clan_id, "clan_name": clan_name },
                "personal_region_id": ""
            })
        })
        .collect();
    Json(json!({ "players": list }))
}

async fn post_players(
    State(state): State<ServerState>,
    connect_info: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
    ext_pw: Option<axum::Extension<JoinPasswordExt>>,
    body: Bytes,
) -> Response {
    let client_ip = extract_client_ip(connect_info, &headers);
    let token = extract_auth_token(&headers);
    let session = state.get_valid_session(token).await;
    let Some(session) = session else {
        tracing::warn!(
            has_auth = !token.is_empty(),
            body_len = body.len(),
            "HTTP POST /players -> 401 unauthorized (missing/unknown session token)"
        );
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "unauthorized" })),
        )
            .into_response();
    };

    let form = parse_form_or_json(&headers, &body);
    let sess_eid = if session.entity_id.is_empty() {
        None
    } else {
        Some(session.entity_id.as_str())
    };
    if let Err(resp) = check_access_gate(
        &state,
        &headers,
        Some(&form),
        ext_pw.as_ref().map(|e| &e.0),
        Some(&session.owner_key),
        sess_eid,
        None,
        &client_ip,
        session.password_ok,
    ) {
        return resp;
    }

    let existing_chars = state.db.list_by_owner(&session.owner_key).unwrap_or_default();
    if existing_chars.len() >= crate::state::DEFAULT_PLAYER_SLOTS {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "character_slot_limit_reached" })),
        )
            .into_response();
    }

    let raw_name = form.get("name").map(|s| s.trim()).unwrap_or("");
    let char_name = if raw_name.is_empty() {
        format!("Pioneer-{}", &Uuid::new_v4().simple().to_string()[..4])
    } else {
        let len = raw_name.chars().count();
        if len > 24 || raw_name.chars().any(char::is_control) {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": "invalid_character_name" })),
            )
                .into_response();
        }
        raw_name.to_string()
    };
    if state
        .db
        .character_name_exists(&char_name)
        .unwrap_or(false)
    {
        return (
            StatusCode::CONFLICT,
            Json(json!({ "error": "character_name_taken" })),
        )
            .into_response();
    }

    let model_info = form.get("model_info").cloned().unwrap_or_default();
    if model_info.len() > 4096 {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "model_info_too_large" })),
        )
            .into_response();
    }

    let job: i32 = form
        .get("job")
        .and_then(|s| s.parse().ok())
        .unwrap_or(0)
        .clamp(0, 7);
    let model_outfit = serde_json::from_str::<Value>(&model_info)
        .ok()
        .and_then(|v| v["starter_outfit"].as_i64())
        .map(|n| n as i32);
    let starter_outfit: usize = form
        .get("starter_outfit")
        .and_then(|s| s.parse::<i32>().ok())
        .or(model_outfit)
        .filter(|&v| (0..=7).contains(&v))
        .unwrap_or(job) as usize;
    let region = form
        .get("region")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_TERRAIN_ID);

    let entity_id = if existing_chars.is_empty()
        && !session.entity_id.is_empty()
        && state
            .db
            .get_by_entity_id(&session.entity_id)
            .ok()
            .flatten()
            .is_none()
    {
        session.entity_id.clone()
    } else {
        Uuid::new_v4().to_string()
    };

    let gender = if form
        .get("gender")
        .is_some_and(|g| g.eq_ignore_ascii_case("female"))
    {
        "female".to_string()
    } else {
        "male".to_string()
    };

    let now = ServerState::now_unix_secs();
    let rec = CharacterRecord {
        entity_id: entity_id.clone(),
        owner_key: session.owner_key.clone(),
        name: char_name,
        job,
        level: 1,
        region_id: crate::state::DEFAULT_REGION_CODE.to_string(),
        terrain_id: DEFAULT_TERRAIN_ID.to_string(),
        pos_x: 63.0,
        pos_y: 71.0,
        disconnected_at: 0.0,
        created_at: now,
        gender,
        model_info,
        exp: 0,
        untrained_count: 0,
        life: 100.0,
        stamina: 100.0,
        energy: 100.0,
        fatigue: 0.0,
    };
    if let Err(err) = state.db.upsert_character(&rec) {
        tracing::error!(%err, "sqlite insert character failed");
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": "db_write_failed" })),
        )
            .into_response();
    }
    state.temp_characters.write().await.remove(&entity_id);

    // Grant and equip starter outfit matching selected outfit/job (matching Gateway.cs)
    const STARTER_OUTFITS: [&str; 8] = [
        "clothes_engineer",
        "clothes_officeworker",
        "clothes_student",
        "clothes_farmer",
        "clothes_waiter",
        "clothes_soldier",
        "clothes_homeworker",
        "clothes_jobless",
    ];
    let outfit_proto = STARTER_OUTFITS[starter_outfit.min(7)];
    let (outfit_name, outfit_icon, outfit_size) = state.catalog.prototype_info(outfit_proto);
    let outfit_item_id = Uuid::new_v4().to_string();
    let outfit_rec = crate::db::ItemRecord {
        item_id: outfit_item_id.clone(),
        entity_id: entity_id.clone(),
        prototype_id: outfit_proto.to_string(),
        name: outfit_name,
        icon: outfit_icon,
        level: 1,
        size: outfit_size,
        durability: 100.0,
        max_durability: 100.0,
        locked: false,
        collectible_id: None,
        generator_id: None,
        created_at: now,
    };
    let _ = state.db.insert_items(std::slice::from_ref(&outfit_rec));
    let _ = state.db.set_equipped(&entity_id, "body", &outfit_item_id);

    let _ = state.bind_session_to_entity(token, &entity_id).await;
    state.db.log_audit(
        now,
        "AUTH",
        &rec.name,
        &client_ip,
        &rec.region_id,
        &format!(
            "Created character '{}' ({}, job={}, outfit={})",
            rec.name,
            crate::state::format_account_tag(&rec.owner_key),
            job,
            outfit_proto
        ),
    );
    tracing::info!(
        %entity_id,
        name = %rec.name,
        job,
        requested_region = region,
        outfit = outfit_proto,
        "HTTP POST /players -> 200 (persisted to SQLite)"
    );
    (StatusCode::OK, Json(json!({ "entity_id": entity_id }))).into_response()
}

async fn get_player_info(
    State(state): State<ServerState>,
    AxumPath(entity_id): AxumPath<String>,
) -> Response {
    let Some(ch) = state.resolve_character(&entity_id).await else {
        return (StatusCode::NOT_FOUND, Json(json!({}))).into_response();
    };
    let (clan_id, clan_name) = state
        .db
        .get_player_clan(&ch.entity_id)
        .ok()
        .flatten()
        .map(|(cid, cname, _)| (cid, cname))
        .unwrap_or_default();
    let personal_region_id = state
        .db
        .get_player_points(&ch.entity_id)
        .ok()
        .and_then(|p| p.personal_region_id)
        .unwrap_or_default();
    (
        StatusCode::OK,
        Json(json!({
            "entity_id": ch.entity_id,
            "freq": 0,
            "name": ch.name,
            "level": ch.level,
            "clan": { "clan_id": clan_id, "clan_name": clan_name },
            "personal_region_id": personal_region_id
        })),
    )
        .into_response()
}

async fn delete_player(
    State(state): State<ServerState>,
    connect_info: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
    AxumPath(entity_id): AxumPath<String>,
) -> Response {
    let client_ip = extract_client_ip(connect_info, &headers);
    let token = extract_auth_token(&headers);
    let session = state.get_valid_session(token).await;
    let Some(session) = session else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "unauthorized" })),
        )
            .into_response();
    };
    let resolved = state.resolve_character(&entity_id).await;
    if let Some(ch) = &resolved {
        if !ch.owner_key.eq_ignore_ascii_case(&session.owner_key) {
            return (
                StatusCode::FORBIDDEN,
                Json(json!({ "error": "forbidden" })),
            )
                .into_response();
        }
    }
    let old_name = resolved
        .map(|c| c.name)
        .unwrap_or_else(|| entity_id.clone());
    let deleted_db = state
        .db
        .delete_character(&entity_id, &session.owner_key)
        .unwrap_or(false);
    let deleted_temp = {
        let mut temps = state.temp_characters.write().await;
        if temps
            .get(&entity_id)
            .is_some_and(|c| c.owner_key.eq_ignore_ascii_case(&session.owner_key))
        {
            temps.remove(&entity_id).is_some()
        } else {
            false
        }
    };
    let deleted = deleted_db || deleted_temp;
    if deleted {
        let _ = state.kick_by_entity(&entity_id).await;
        let fallback_eid = state
            .db
            .list_by_owner(&session.owner_key)
            .ok()
            .and_then(|mut v| v.drain(..).next().map(|c| c.entity_id))
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        let mut rebound_tokens = Vec::new();
        {
            let mut sessions = state.sessions.write().await;
            for (tok_k, s) in sessions.iter_mut() {
                if s.entity_id == entity_id {
                    s.entity_id = fallback_eid.clone();
                    rebound_tokens.push(tok_k.clone());
                }
            }
        }
        for tok_k in rebound_tokens {
            let _ = state.db.update_session_entity(&tok_k, &fallback_eid);
        }
        state.db.log_audit(
            ServerState::now_unix_secs(),
            "AUTH",
            &old_name,
            &client_ip,
            "",
            &format!(
                "Deleted character '{}' ({})",
                old_name,
                crate::state::format_account_tag(&session.owner_key)
            ),
        );
    }
    tracing::info!(%entity_id, deleted, "HTTP DELETE /players/:entity_id -> 200");
    (StatusCode::OK, Json(json!({ "deletes_at": Value::Null }))).into_response()
}

async fn cancel_player_deletion(
    State(state): State<ServerState>,
    headers: HeaderMap,
    AxumPath(entity_id): AxumPath<String>,
    _body: Bytes,
) -> Response {
    let token = extract_auth_token(&headers);
    let Some(session) = state.get_valid_session(token).await else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "unauthorized" })),
        )
            .into_response();
    };
    if let Some(ch) = state.resolve_character(&entity_id).await {
        if !ch.owner_key.eq_ignore_ascii_case(&session.owner_key) {
            return (
                StatusCode::FORBIDDEN,
                Json(json!({ "error": "forbidden" })),
            )
                .into_response();
        }
    }
    tracing::info!(%entity_id, "HTTP POST /players/:entity_id/cancel_player_deletion -> 200");
    (StatusCode::OK, Json(json!({ "ok": true }))).into_response()
}

async fn get_admission(
    State(state): State<ServerState>,
    connect_info: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
    ext_pw: Option<axum::Extension<JoinPasswordExt>>,
) -> Response {
    let client_ip = extract_client_ip(connect_info, &headers);
    let tok = extract_auth_token(&headers);
    let sess = if tok.is_empty() {
        None
    } else {
        state.get_valid_session(tok).await
    };
    if let Err(resp) = check_access_gate(
        &state,
        &headers,
        None,
        ext_pw.as_ref().map(|e| &e.0),
        sess.as_ref().map(|s| s.owner_key.as_str()),
        sess.as_ref().map(|s| s.entity_id.as_str()),
        None,
        &client_ip,
        sess.as_ref().is_some_and(|s| s.password_ok),
    ) {
        return resp;
    }
    Json(json!({ "admitted": true })).into_response()
}

#[derive(Deserialize)]
struct EntryQuery {
    entity_id: Option<String>,
}

async fn get_entry(
    State(state): State<ServerState>,
    connect_info: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
    ext_pw: Option<axum::Extension<JoinPasswordExt>>,
    Query(q): Query<EntryQuery>,
) -> Response {
    let client_ip = extract_client_ip(connect_info, &headers);
    let tok = extract_auth_token(&headers);
    let sess = if tok.is_empty() {
        None
    } else {
        state.get_valid_session(tok).await
    };
    let target_eid = q
        .entity_id
        .as_deref()
        .or_else(|| sess.as_ref().map(|s| s.entity_id.as_str()));
    if let Err(resp) = check_access_gate(
        &state,
        &headers,
        None,
        ext_pw.as_ref().map(|e| &e.0),
        sess.as_ref().map(|s| s.owner_key.as_str()),
        target_eid,
        None,
        &client_ip,
        sess.as_ref().is_some_and(|s| s.password_ok),
    ) {
        return resp;
    }
    if let Some(eid) = q.entity_id.as_deref() {
        if !tok.is_empty() {
            let _ = state.bind_session_to_entity(tok, eid).await;
        }
    }
    let host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .and_then(sanitize_host_header)
        .map(host_without_port)
        .filter(|h| !h.is_empty())
        .unwrap_or(&state.config.public_host);
    let tcp_addr = format_host_port(host, state.game_tcp_port);
    tracing::info!(%tcp_addr, %client_ip, "HTTP GET /entry -> 200");
    Json(json!({
        "frontend_addresses": [tcp_addr],
        "radiotower_addresses": [tcp_addr],
        "cluster_mode": "Online",
        "server_mode": state.config.server_mode,
        "cheats_allowed": state.config.server_mode.eq_ignore_ascii_case("sandbox")
    }))
    .into_response()
}

async fn get_region_pinboard(
    State(state): State<ServerState>,
    AxumPath(region_id): AxumPath<String>,
) -> Response {
    let entries = state
        .db
        .list_pinboard_entries(&region_id, 50)
        .unwrap_or_default();
    let contents: Vec<Value> = entries
        .into_iter()
        .map(|entry| {
            json!({
                "content": entry.content,
                "radio_id": {
                    "freq": entry.freq,
                    "name": entry.player_name,
                },
                "id": entry.entity_id,
                "at": entry.created_at,
            })
        })
        .collect();
    Json(json!({ "contents": contents })).into_response()
}

fn resolve_safe_asset_path(base: &Path, raw_rel: &str) -> Option<PathBuf> {
    let rel = raw_rel.trim_start_matches('/');
    if rel.is_empty() || rel.contains('\0') {
        return None;
    }
    let mut clean = PathBuf::new();
    for comp in Path::new(rel).components() {
        match comp {
            Component::Normal(seg) => clean.push(seg),
            _ => return None,
        }
    }
    let direct = base.join(&clean);
    if direct.is_file() {
        return Some(direct);
    }
    let with_json = base.join(format!("{}.json", clean.display()));
    if with_json.is_file() {
        return Some(with_json);
    }
    None
}

fn asset_content_type(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("json") => "application/json; charset=utf-8",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("wav") => "audio/wav",
        Some("ogg") => "audio/ogg",
        Some("txt" | "yml" | "yaml") => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

async fn get_asset_file(
    State(state): State<ServerState>,
    AxumPath(rel): AxumPath<String>,
) -> Response {
    let Some(base) = &state.config.assets_dir else {
        tracing::warn!(%rel, "HTTP GET /assets -> 404 (assets_dir not configured)");
        return (StatusCode::NOT_FOUND, "assets_dir not configured").into_response();
    };
    if rel.contains("..") {
        tracing::warn!(%rel, "HTTP GET /assets -> 400 (invalid asset path)");
        return (StatusCode::BAD_REQUEST, "invalid asset path").into_response();
    }
    let Some(path) = resolve_safe_asset_path(base, &rel) else {
        tracing::warn!(%rel, base = %base.display(), "HTTP GET /assets -> 404 (asset not found)");
        return (StatusCode::NOT_FOUND, "asset not found").into_response();
    };
    let (Ok(canon_base), Ok(canon_path)) = (
        tokio::fs::canonicalize(base).await,
        tokio::fs::canonicalize(&path).await,
    ) else {
        tracing::warn!(%rel, "HTTP GET /assets -> 404 (canonicalize failed)");
        return (StatusCode::NOT_FOUND, "asset not found").into_response();
    };
    if !canon_path.starts_with(&canon_base) {
        tracing::warn!(%rel, "HTTP GET /assets -> 403 (path outside assets_dir)");
        return (StatusCode::FORBIDDEN, "forbidden asset path").into_response();
    }
    let ctype = asset_content_type(&canon_path);
    match tokio::fs::read(&canon_path).await {
        Ok(bytes) => (StatusCode::OK, [(header::CONTENT_TYPE, ctype)], bytes).into_response(),
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, "read failed").into_response(),
    }
}

fn parse_chunk_xy(s: &str) -> Option<(i32, i32)> {
    let last = s.rsplit('/').next().unwrap_or(s);
    let (xs, ys) = last.split_once(',')?;
    let x = xs.trim().parse::<i32>().ok()?;
    let y = ys.trim().parse::<i32>().ok()?;
    if x < 0 || y < 0 {
        return None;
    }
    Some((x, y))
}

async fn get_terrain_route(
    State(state): State<ServerState>,
    AxumPath(raw): AxumPath<String>,
) -> Response {
    let clean = raw.trim_start_matches('/');
    let (region_id, tail) = match clean.split_once('/') {
        Some((r, t)) => (r, t),
        None => (clean, ""),
    };
    if region_id.is_empty()
        || region_id.len() > 64
        || !region_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return (StatusCode::BAD_REQUEST, "invalid terrain id").into_response();
    }
    let resolved_id = crate::state::terrain_id_for_region(region_id);
    let is_known = crate::state::KNOWN_REGION_TEMPLATES
        .iter()
        .any(|m| m.terrain_id.eq_ignore_ascii_case(&resolved_id))
        || state
            .terrains
            .list_available_terrains()
            .iter()
            .any(|t| t.eq_ignore_ascii_case(&resolved_id));
    if !is_known {
        return (StatusCode::NOT_FOUND, "unknown terrain").into_response();
    }
    let terrain = state.terrains.get_or_load(region_id).await;
    if tail.is_empty() {
        return (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
            terrain.info_json.clone(),
        )
            .into_response();
    }
    if tail.eq_ignore_ascii_case("whole_biomes") {
        return (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/octet-stream")],
            terrain.biomes.clone(),
        )
            .into_response();
    }
    let Some((cx, cy)) = parse_chunk_xy(tail) else {
        return (StatusCode::BAD_REQUEST, "invalid chunk coordinate").into_response();
    };
    if (cx as usize) >= terrain.num_chunks_x() || (cy as usize) >= terrain.num_chunks_y() {
        return (StatusCode::NOT_FOUND, "chunk out of bounds").into_response();
    }
    let bytes = if tail.starts_with("ocean/") {
        terrain.chunk_ocean(cx, cy)
    } else if tail.starts_with("rivers/") {
        terrain.chunk_rivers(cx, cy)
    } else {
        terrain.chunk_combined(cx, cy)
    };
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/octet-stream")],
        bytes,
    )
        .into_response()
}

// =============================================================================
// Community Server Directory (Source of Truth) & Admin Moderation API + Web UI
// =============================================================================

#[derive(Deserialize)]
struct DirectoryHeartbeatReq {
    server_id: Option<String>,
    name: String,
    gateway: String,
    region: Option<String>,
    online_players: Option<usize>,
    max_players: Option<usize>,
    password_required: Option<bool>,
    pvp_enabled: Option<bool>,
    version: Option<String>,
    nonce: Option<String>,
    ts: Option<i64>,
    exe_sha256: Option<String>,
    assets_digest: Option<String>,
    attestation_sig: Option<String>,
}

#[derive(Deserialize)]
struct AttestationQuery {
    nonce: Option<String>,
}

fn validate_directory_gateway_url(raw: &str) -> Option<String> {
    let gw = raw.trim().trim_end_matches('/');
    if gw.len() > 200
        || gw.is_empty()
        || gw.chars().any(|c| c.is_control() || c.is_whitespace())
        || gw.contains('@')
        || gw.contains('?')
        || gw.contains('#')
        || gw.contains('\\')
    {
        return None;
    }
    let after_scheme = gw
        .strip_prefix("http://")
        .or_else(|| gw.strip_prefix("https://"))?;
    let authority = after_scheme.split('/').next()?;
    if authority.is_empty() {
        return None;
    }
    let host_raw = host_without_port(authority);
    let host_inner = host_raw.trim_start_matches('[').trim_end_matches(']');
    if host_inner.is_empty() {
        return None;
    }
    if let Ok(ip) = host_inner.parse::<IpAddr>() {
        let canon = ip.to_canonical();
        match canon {
            IpAddr::V4(v4) => {
                // Block unspecified (0.0.0.0/8) and link-local cloud metadata (169.254.0.0/16)
                if v4.is_unspecified() || v4.is_link_local() {
                    return None;
                }
            }
            IpAddr::V6(v6) => {
                if v6.is_unspecified() || (v6.segments()[0] & 0xffc0) == 0xfe80 {
                    return None;
                }
            }
        }
    } else if !host_inner
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
    {
        return None;
    }
    Some(gw.to_string())
}

async fn get_api_attestation(
    State(state): State<ServerState>,
    Query(q): Query<AttestationQuery>,
) -> Json<Value> {
    let nonce = q.nonce.unwrap_or_default();
    let proof = if crate::attestation::is_valid_nonce(&nonce) {
        state.effective_attestation_key().map(|key| {
            crate::attestation::sign_probe_response(
                key,
                &nonce,
                &state.self_exe_sha256,
                &state.assets_digest,
                crate::state::SERVER_VERSION,
            )
        })
    } else {
        None
    };
    Json(json!({
        "ok": true,
        "version": crate::state::SERVER_VERSION,
        "release_id": state.attestation_release_id,
        "git_commit": crate::attestation::COMPILED_GIT_COMMIT.unwrap_or("unknown"),
        "exe_sha256": state.self_exe_sha256,
        "assets_digest": state.assets_digest,
        "nonce": nonce,
        "proof": proof,
        "rules": {
            "max_players": state.config.max_players,
            "region": state.config.region_tag,
            "collect_delay_ms": state.config.collect_delay_ms,
            "craft_delay_ms": state.config.craft_delay_ms,
            "build_delay_ms": state.config.build_delay_ms,
        }
    }))
}

#[derive(Deserialize)]
struct DirectoryChallengeQuery {
    server_id: Option<String>,
    gateway: String,
}

async fn get_directory_challenge(
    State(state): State<ServerState>,
    Query(q): Query<DirectoryChallengeQuery>,
) -> Response {
    let Some(gw) = validate_directory_gateway_url(&q.gateway) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "invalid_gateway" })),
        )
            .into_response();
    };
    let sid = q
        .server_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= 128 && !s.chars().any(char::is_control))
        .unwrap_or(&gw)
        .to_string();
    let now = ServerState::now_unix_secs();
    let nonce = state.ca_challenges.issue(&sid, &gw, now);
    Json(json!({
        "ok": true,
        "nonce": nonce,
        "server_id": sid,
        "gateway": gw,
        "expires_in": 90
    }))
    .into_response()
}

async fn get_directory_servers(
    State(state): State<ServerState>,
    headers: HeaderMap,
) -> Json<Value> {
    let base = root_url(&headers, &state);
    let now = ServerState::now_unix_secs();
    let servers = state.list_live_directory_servers(&base, now).await;
    Json(json!({
        "ok": true,
        "count": servers.len(),
        "servers": servers
    }))
}

async fn post_directory_heartbeat(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(req): Json<DirectoryHeartbeatReq>,
) -> Response {
    if !state.config.role.serves_ca() {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "not_a_ca", "role": state.config.role.as_str() })),
        )
            .into_response();
    }
    if let Some(expected) = state
        .config
        .directory_secret
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let provided = headers
            .get("x-directory-secret")
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .unwrap_or("");
        if !crate::attestation::ct_eq_str(provided, expected) {
            return (
                StatusCode::UNAUTHORIZED,
                Json(json!({ "error": "invalid_directory_secret" })),
            )
                .into_response();
        }
    }

    let Some(gw) = validate_directory_gateway_url(&req.gateway) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "invalid_server_entry" })),
        )
            .into_response();
    };
    let name = req.name.trim().to_string();
    if name.is_empty() || name.len() > 80 || name.chars().any(char::is_control) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "invalid_server_entry" })),
        )
            .into_response();
    }
    let now = ServerState::now_unix_secs();
    let sid = req
        .server_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| gw.clone());
    let version = req
        .version
        .clone()
        .unwrap_or_else(|| crate::state::SERVER_VERSION.to_string());

    let requested_region = req.region.as_deref().unwrap_or("Global");
    let requested_max_players = req.max_players.unwrap_or(50);
    let canon_region = match crate::state::validate_community_server_rules(
        &version,
        requested_region,
        requested_max_players,
        None,
        None,
        None,
    ) {
        Ok(r) => r.to_string(),
        Err(reason) => {
            tracing::warn!(%sid, %gw, %reason, "CA rejected non-compliant heartbeat");
            return (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(json!({
                    "error": "server_rules_noncompliant",
                    "reason": reason
                })),
            )
                .into_response();
        }
    };

    // CA binary & asset attestation enforcement (when CA allowlist or require_attestation is active)
    let allowlist_opt = state.ca_allowlist.read().await.clone();
    let enforce_ca = state.config.ca_require_attestation
        || allowlist_opt.as_ref().is_some_and(|a| a.require_attestation || !a.releases.is_empty());
    let mut verified_flag: Option<bool> = None;
    if enforce_ca {
        let Some(ref allowlist) = allowlist_opt else {
            return (
                StatusCode::FORBIDDEN,
                Json(json!({ "error": "untrusted_server_binary", "reason": "ca_allowlist_not_configured" })),
            )
                .into_response();
        };
        let Some(nonce) = req.nonce.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
            return (
                StatusCode::FORBIDDEN,
                Json(json!({ "error": "untrusted_server_binary", "reason": "missing_challenge_nonce" })),
            )
                .into_response();
        };
        let Some(ts) = req.ts else {
            return (
                StatusCode::FORBIDDEN,
                Json(json!({ "error": "untrusted_server_binary", "reason": "missing_timestamp" })),
            )
                .into_response();
        };
        if (now as i64 - ts).abs() > 120 {
            return (
                StatusCode::FORBIDDEN,
                Json(json!({ "error": "untrusted_server_binary", "reason": "timestamp_out_of_window" })),
            )
                .into_response();
        }
        if !state.ca_challenges.consume_and_verify(nonce, &sid, &gw, now) {
            return (
                StatusCode::FORBIDDEN,
                Json(json!({ "error": "untrusted_server_binary", "reason": "invalid_or_expired_nonce" })),
            )
                .into_response();
        }
        let exe_hash = req.exe_sha256.as_deref().unwrap_or("");
        let assets_hash = req.assets_digest.as_deref().unwrap_or("");
        let sig = req.attestation_sig.as_deref().unwrap_or("");
        let Some(rel) = allowlist.find_matching_release(exe_hash, assets_hash) else {
            tracing::warn!(%sid, %gw, %exe_hash, "CA rejected unregistered/modified server binary");
            return (
                StatusCode::FORBIDDEN,
                Json(json!({ "error": "untrusted_server_binary", "reason": "binary_or_assets_not_in_allowlist" })),
            )
                .into_response();
        };
        let expected_sig = crate::attestation::sign_attestation_claim(
            &rel.hmac_key,
            nonce,
            &sid,
            &gw,
            exe_hash,
            assets_hash,
            &version,
            ts,
        );
        if !crate::attestation::ct_eq_hex(sig, &expected_sig) {
            tracing::warn!(%sid, %gw, release = %rel.release_id, "CA rejected invalid attestation signature");
            return (
                StatusCode::FORBIDDEN,
                Json(json!({ "error": "untrusted_server_binary", "reason": "invalid_attestation_signature" })),
            )
                .into_response();
        }

        // Active reverse probe back to candidate gateway to prove live identity
        let probe_nonce = uuid::Uuid::new_v4().simple().to_string();
        let probe_url = format!("{gw}/api/attestation?nonce={probe_nonce}");
        let Some(probe_body) = crate::fetch_http_get_url(&probe_url).await else {
            return (
                StatusCode::FORBIDDEN,
                Json(json!({ "error": "untrusted_server_binary", "reason": "reverse_probe_unreachable" })),
            )
                .into_response();
        };
        let Ok(probe_json) = serde_json::from_str::<Value>(&probe_body) else {
            return (
                StatusCode::FORBIDDEN,
                Json(json!({ "error": "untrusted_server_binary", "reason": "reverse_probe_invalid_json" })),
            )
                .into_response();
        };
        let p_exe = probe_json["exe_sha256"].as_str().unwrap_or("");
        let p_assets = probe_json["assets_digest"].as_str().unwrap_or("");
        let p_proof = probe_json["proof"].as_str().unwrap_or("");
        let p_ver = probe_json["version"].as_str().unwrap_or(crate::state::SERVER_VERSION);
        let expected_probe = crate::attestation::sign_probe_response(
            &rel.hmac_key,
            &probe_nonce,
            p_exe,
            p_assets,
            p_ver,
        );
        if !crate::attestation::ct_eq_hex(p_exe, exe_hash)
            || !crate::attestation::ct_eq_hex(p_assets, assets_hash)
            || !crate::attestation::ct_eq_hex(p_proof, &expected_probe)
        {
            tracing::warn!(%sid, %gw, "CA reverse attestation probe mismatch");
            return (
                StatusCode::FORBIDDEN,
                Json(json!({ "error": "untrusted_server_binary", "reason": "reverse_probe_mismatch" })),
            )
                .into_response();
        }
        verified_flag = Some(true);
    }

    // Enforce CA manual/auto approval policy when a registration exists or ca_require_approval is enabled
    let existing_reg = state
        .db
        .get_ca_registration(&sid)
        .ok()
        .flatten()
        .or_else(|| state.db.get_ca_registration_by_gateway(&gw).ok().flatten());
    if let Some(ref reg) = existing_reg {
        if reg.status == "rejected" || reg.status == "revoked" {
            return (
                StatusCode::FORBIDDEN,
                Json(json!({
                    "error": "server_registration_rejected",
                    "status": reg.status,
                    "reason": reg.reason
                })),
            )
                .into_response();
        }
        if reg.status == "pending" && !state.config.ca_auto_approve_attested {
            return (
                StatusCode::ACCEPTED,
                Json(json!({
                    "ok": true,
                    "server_id": sid,
                    "status": "pending",
                    "listed": false,
                    "reason": "awaiting_ca_owner_approval"
                })),
            )
                .into_response();
        }
    } else if state.config.ca_require_approval && !state.config.ca_auto_approve_attested {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({
                "error": "ca_approval_required",
                "reason": "submit_registration_via_POST_/api/ca/register_first"
            })),
        )
            .into_response();
    }

    {
        let mut dir = state.directory_servers.write().await;
        dir.retain(|_, v| now - v.last_seen_at <= 180.0);
        if !dir.contains_key(&sid) && dir.len() >= 256 {
            return (
                StatusCode::TOO_MANY_REQUESTS,
                Json(json!({ "error": "directory_full" })),
            )
                .into_response();
        }
    }

    let official = state.is_official_gateway(&gw);
    let entry = DirectoryServerEntry {
        server_id: sid.clone(),
        name,
        gateway: gw,
        region: canon_region,
        online_players: req.online_players.unwrap_or(0),
        max_players: requested_max_players,
        password_required: req.password_required.unwrap_or(false),
        pvp_enabled: req.pvp_enabled.unwrap_or(false),
        verified: verified_flag,
        official,
        version,
        last_seen_at: now,
    };
    state.upsert_directory_server(entry).await;
    Json(json!({ "ok": true, "server_id": sid, "verified": verified_flag == Some(true) })).into_response()
}

#[derive(Deserialize)]
struct CaMarketIndexPushReq {
    server_id: String,
    items: Vec<crate::state::MarketIndexItem>,
}

/// Read-only Federated Market Price Index ingestion (`POST /api/ca/market-index`).
/// Only trusted servers currently listed in the CA directory may push anonymized sale averages.
async fn post_ca_market_index(
    State(state): State<ServerState>,
    Json(req): Json<CaMarketIndexPushReq>,
) -> Response {
    if !state.config.role.serves_ca() {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "not_a_ca" })),
        )
            .into_response();
    }
    let sid = req.server_id.trim().to_string();
    let is_trusted = state.directory_servers.read().await.contains_key(&sid);
    if sid.is_empty() || !is_trusted {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({
                "error": "untrusted_market_reporter",
                "reason": "server_must_be_active_in_ca_directory"
            })),
        )
            .into_response();
    }
    let sanitized: Vec<crate::state::MarketIndexItem> = req
        .items
        .into_iter()
        .filter(|it| {
            !it.prototype.trim().is_empty()
                && it.prototype.len() <= 96
                && it.avg_price > 0
                && it.min_price > 0
                && it.max_price >= it.min_price
                && it.volume > 0
        })
        .take(250)
        .collect();
    let count = sanitized.len();
    let now = ServerState::now_unix_secs();
    let mut map = state.market_index_reports.write().await;
    map.retain(|_, r| now - r.updated_at <= 600.0);
    map.insert(
        sid.clone(),
        crate::state::MarketIndexReport {
            server_id: sid,
            updated_at: now,
            items: sanitized,
        },
    );
    Json(json!({ "ok": true, "accepted_items": count })).into_response()
}

/// Public Read-Only Federated Market Price Index (`GET /api/market-index`).
/// Aggregates anonymized prices across all trusted Community Servers (zero dupe risk).
async fn get_market_index(State(state): State<ServerState>) -> Response {
    let now = ServerState::now_unix_secs();
    let reports = state.market_index_reports.read().await;
    let mut agg: std::collections::BTreeMap<String, (String, i128, i64, i64, u64, usize)> =
        std::collections::BTreeMap::new();
    let mut active_servers = 0usize;
    for r in reports.values() {
        if now - r.updated_at > 600.0 {
            continue;
        }
        active_servers += 1;
        for it in &r.items {
            let entry = agg.entry(it.prototype.clone()).or_insert_with(|| {
                (it.name.clone(), 0, i64::MAX, 0, 0, 0)
            });
            entry.1 += (it.avg_price as i128) * (it.volume as i128);
            entry.2 = entry.2.min(it.min_price);
            entry.3 = entry.3.max(it.max_price);
            entry.4 += it.volume;
            entry.5 += 1;
        }
    }
    let items: Vec<Value> = agg
        .into_iter()
        .map(|(proto, (name, weighted_sum, min_p, max_p, vol, srv_cnt))| {
            let avg_p = if vol > 0 {
                (weighted_sum / (vol as i128)) as i64
            } else {
                0
            };
            json!({
                "prototype": proto,
                "name": name,
                "avg_price": avg_p,
                "min_price": min_p,
                "max_price": max_p,
                "volume": vol,
                "servers": srv_cnt
            })
        })
        .collect();
    (
        [
            (header::ACCESS_CONTROL_ALLOW_ORIGIN, "*"),
            (header::CACHE_CONTROL, "public, max-age=30"),
        ],
        Json(json!({
            "version": crate::state::SERVER_VERSION,
            "mode": "read_only_index",
            "contributing_servers": active_servers,
            "items": items
        })),
    )
        .into_response()
}

#[derive(Deserialize)]
struct CaRegisterServerReq {
    server_id: Option<String>,
    name: String,
    gateway: String,
    region: Option<String>,
    owner_contact: Option<String>,
    version: Option<String>,
    nonce: Option<String>,
    ts: Option<i64>,
    exe_sha256: Option<String>,
    assets_digest: Option<String>,
    attestation_sig: Option<String>,
}

#[derive(Deserialize)]
struct CaStatusQuery {
    server_id: Option<String>,
    gateway: Option<String>,
}

/// Community Server CA Registration Endpoint (`POST /api/ca/register`).
///
/// Always performs active reverse-probe cryptographic integrity verification against
/// the candidate server's `/api/attestation?nonce=...` endpoint:
/// - Any server whose binary (`exe_sha256`) or core gameplay assets (`assets_digest`)
///   were altered / do not match the CA allowlist (or CA canonical build hashes) is
///   **immediately REJECTED** (`403 untrusted_server_binary`) and persisted as `rejected`.
/// - Verified unmodified servers are either:
///   - **Auto-approved** immediately (`200 approved`) when `DURANGO_CA_AUTO_APPROVE_ATTESTED=true`, OR
///   - Queued as `pending` (`202 pending`) for manual CA owner review via `/admin`.
async fn post_ca_register(
    State(state): State<ServerState>,
    Json(req): Json<CaRegisterServerReq>,
) -> Response {
    if !state.config.role.serves_ca() {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "not_a_ca", "role": state.config.role.as_str() })),
        )
            .into_response();
    }

    let Some(gw) = validate_directory_gateway_url(&req.gateway) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "invalid_gateway" })),
        )
            .into_response();
    };
    let name = req.name.trim().to_string();
    if name.is_empty() || name.len() > 80 || name.chars().any(char::is_control) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "invalid_server_name" })),
        )
            .into_response();
    }
    let region = req
        .region
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= 40 && !s.chars().any(char::is_control))
        .unwrap_or("Global")
        .to_string();
    let owner_contact = req
        .owner_contact
        .as_deref()
        .map(str::trim)
        .filter(|s| s.len() <= 120 && !s.chars().any(char::is_control))
        .unwrap_or("")
        .to_string();
    let version = req
        .version
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= 32)
        .unwrap_or(crate::state::SERVER_VERSION)
        .to_string();
    let sid = req
        .server_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= 128 && !s.chars().any(char::is_control))
        .map(ToString::to_string)
        .unwrap_or_else(|| gw.clone());

    let now = ServerState::now_unix_secs();

    let reject_and_record = |exe_hash: String, assets_hash: String, rel_id: String, reason: &str| {
        let rec = CaServerRegistrationRecord {
            server_id: sid.clone(),
            name: name.clone(),
            gateway: gw.clone(),
            region: region.clone(),
            owner_contact: owner_contact.clone(),
            exe_sha256: exe_hash,
            assets_digest: assets_hash,
            release_id: rel_id,
            status: "rejected".to_string(),
            reason: reason.to_string(),
            created_at: now,
            updated_at: now,
        };
        let _ = state.db.upsert_ca_registration(&rec);
        state.db.log_audit(
            now,
            "ca_reject",
            &sid,
            "",
            "",
            &format!("CA rejected server '{name}' ({gw}): {reason}"),
        );
        (
            StatusCode::FORBIDDEN,
            Json(json!({
                "ok": false,
                "error": "untrusted_server_binary",
                "status": "rejected",
                "server_id": sid,
                "reason": reason
            })),
        )
            .into_response()
    };

    // Step 1: Active live reverse probe to candidate server's `/api/attestation?nonce=...`
    let probe_nonce = uuid::Uuid::new_v4().simple().to_string();
    let probe_url = format!("{gw}/api/attestation?nonce={probe_nonce}");
    let Some(probe_body) = crate::fetch_http_get_url(&probe_url).await else {
        return reject_and_record(
            req.exe_sha256.clone().unwrap_or_default(),
            req.assets_digest.clone().unwrap_or_default(),
            String::new(),
            "reverse_probe_unreachable",
        );
    };
    let Ok(probe_json) = serde_json::from_str::<Value>(&probe_body) else {
        return reject_and_record(
            req.exe_sha256.clone().unwrap_or_default(),
            req.assets_digest.clone().unwrap_or_default(),
            String::new(),
            "reverse_probe_invalid_json",
        );
    };
    let p_exe = probe_json["exe_sha256"].as_str().unwrap_or("").to_string();
    let p_assets = probe_json["assets_digest"].as_str().unwrap_or("").to_string();
    let p_proof = probe_json["proof"].as_str().unwrap_or("");
    let p_ver = probe_json["version"].as_str().unwrap_or(&version);
    let p_rel = probe_json["release_id"].as_str().unwrap_or("").to_string();

    if p_exe.is_empty() {
        return reject_and_record(p_exe, p_assets, p_rel, "missing_probe_exe_sha256");
    }
    if let Some(claimed_exe) = req.exe_sha256.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        if !crate::attestation::ct_eq_hex(claimed_exe, &p_exe) {
            return reject_and_record(p_exe, p_assets, p_rel, "claimed_exe_sha256_mismatch");
        }
    }
    if let Some(claimed_assets) = req.assets_digest.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        if !crate::attestation::ct_eq_hex(claimed_assets, &p_assets) {
            return reject_and_record(p_exe, p_assets, p_rel, "claimed_assets_digest_mismatch");
        }
    }

    // Step 1b: Validate Community Server rules consistency (version, region, max_players, gameplay timings)
    let p_rules = &probe_json["rules"];
    let p_max_players = p_rules["max_players"].as_u64().unwrap_or(50) as usize;
    let p_region = p_rules["region"].as_str().unwrap_or(&region);
    let p_collect_ms = p_rules["collect_delay_ms"].as_u64();
    let p_craft_ms = p_rules["craft_delay_ms"].as_u64();
    let p_build_ms = p_rules["build_delay_ms"].as_u64();
    if let Err(reason) = crate::state::validate_community_server_rules(
        p_ver,
        p_region,
        p_max_players,
        p_collect_ms,
        p_craft_ms,
        p_build_ms,
    ) {
        tracing::warn!(%sid, %gw, %reason, "CA rejected non-compliant server rules during registration");
        return reject_and_record(p_exe, p_assets, p_rel, &format!("rules_noncompliant:{reason}"));
    }

    // Step 2: Verify binary + assets integrity against CA Allowlist (or canonical CA self-hash fallback)
    let allowlist_opt = state.ca_allowlist.read().await.clone();
    let verified_release_id: String;
    if let Some(ref allowlist) = allowlist_opt {
        let Some(rel) = allowlist.find_matching_release(&p_exe, &p_assets) else {
            tracing::warn!(%sid, %gw, %p_exe, "CA rejected modified server binary/assets during registration");
            return reject_and_record(p_exe, p_assets, p_rel, "binary_or_assets_altered");
        };
        // Verify reverse-probe HMAC proof
        let expected_probe = crate::attestation::sign_probe_response(
            &rel.hmac_key,
            &probe_nonce,
            &p_exe,
            &p_assets,
            p_ver,
        );
        if !crate::attestation::ct_eq_hex(p_proof, &expected_probe) {
            return reject_and_record(p_exe, p_assets, rel.release_id.clone(), "reverse_probe_signature_invalid");
        }
        // If caller also supplied challenge nonce/sig, validate it strictly too
        if let Some(nonce) = req.nonce.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let Some(ts) = req.ts else {
                return reject_and_record(p_exe, p_assets, rel.release_id.clone(), "missing_timestamp");
            };
            if (now as i64 - ts).abs() > 120 {
                return reject_and_record(p_exe, p_assets, rel.release_id.clone(), "timestamp_out_of_window");
            }
            if !state.ca_challenges.consume_and_verify(nonce, &sid, &gw, now) {
                return reject_and_record(p_exe, p_assets, rel.release_id.clone(), "invalid_or_expired_nonce");
            }
            let sig = req.attestation_sig.as_deref().unwrap_or("");
            let expected_sig = crate::attestation::sign_attestation_claim(
                &rel.hmac_key,
                nonce,
                &sid,
                &gw,
                &p_exe,
                &p_assets,
                &version,
                ts,
            );
            if !crate::attestation::ct_eq_hex(sig, &expected_sig) {
                return reject_and_record(p_exe, p_assets, rel.release_id.clone(), "invalid_attestation_signature");
            }
        }
        verified_release_id = rel.release_id.clone();
    } else if state.config.ca_require_attestation {
        return reject_and_record(p_exe, p_assets, p_rel, "ca_allowlist_not_configured");
    } else {
        // No external allowlist file configured yet: enforce strict exact binary & asset parity with the Official CA binary
        if !crate::attestation::ct_eq_hex(&p_exe, &state.self_exe_sha256)
            || !crate::attestation::ct_eq_hex(&p_assets, &state.assets_digest)
        {
            tracing::warn!(%sid, %gw, %p_exe, expected_exe = %state.self_exe_sha256, "CA rejected modified server binary/assets (self-parity check)");
            return reject_and_record(p_exe, p_assets, p_rel, "binary_or_assets_altered");
        }
        verified_release_id = if p_rel.is_empty() {
            state.attestation_release_id.clone()
        } else {
            p_rel
        };
    }

    // Step 3: Integrity passed! Apply manual vs automatic approval policy.
    let existing = state.db.get_ca_registration(&sid).ok().flatten();
    if let Some(ref prev) = existing {
        if prev.status == "revoked" {
            return (
                StatusCode::FORBIDDEN,
                Json(json!({
                    "ok": false,
                    "error": "server_revoked_by_ca",
                    "status": "revoked",
                    "server_id": sid,
                    "reason": prev.reason
                })),
            )
                .into_response();
        }
    }

    let already_approved = existing.as_ref().is_some_and(|r| r.status == "approved");
    let auto_approve = state.config.ca_auto_approve_attested;
    let final_status = if already_approved || auto_approve {
        "approved"
    } else {
        "pending"
    };
    let final_reason = if already_approved {
        "previously_approved"
    } else if auto_approve {
        "auto_approved_attested"
    } else {
        "integrity_verified_awaiting_ca_owner"
    };

    let rec = CaServerRegistrationRecord {
        server_id: sid.clone(),
        name: name.clone(),
        gateway: gw.clone(),
        region: region.clone(),
        owner_contact,
        exe_sha256: p_exe,
        assets_digest: p_assets,
        release_id: verified_release_id.clone(),
        status: final_status.to_string(),
        reason: final_reason.to_string(),
        created_at: existing.as_ref().map(|r| r.created_at).unwrap_or(now),
        updated_at: now,
    };
    let _ = state.db.upsert_ca_registration(&rec);

    if final_status == "approved" {
        let entry = DirectoryServerEntry {
            server_id: sid.clone(),
            name: name.clone(),
            gateway: gw.clone(),
            region,
            online_players: 0,
            max_players: p_max_players,
            password_required: false,
            pvp_enabled: false,
            verified: Some(true),
            official: state.is_official_gateway(&gw),
            version,
            last_seen_at: now,
        };
        state.upsert_directory_server(entry).await;
        state.db.log_audit(
            now,
            "ca_approve",
            &sid,
            "",
            "",
            &format!("CA approved verified server '{name}' ({gw}) [{final_reason}]"),
        );
        return Json(json!({
            "ok": true,
            "server_id": sid,
            "status": "approved",
            "auto_approved": auto_approve && !already_approved,
            "verified": true,
            "release_id": verified_release_id
        }))
        .into_response();
    }

    state.db.log_audit(
        now,
        "ca_request_pending",
        &sid,
        "",
        "",
        &format!("CA queued verified server '{name}' ({gw}) for manual owner approval"),
    );
    (
        StatusCode::ACCEPTED,
        Json(json!({
            "ok": true,
            "server_id": sid,
            "status": "pending",
            "verified": true,
            "release_id": verified_release_id,
            "message": "Server binary and assets passed integrity verification. Queued for CA owner approval."
        })),
    )
        .into_response()
}

async fn get_ca_status(
    State(state): State<ServerState>,
    Query(q): Query<CaStatusQuery>,
) -> Response {
    if !state.config.role.serves_ca() {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "not_a_ca", "role": state.config.role.as_str() })),
        )
            .into_response();
    }
    let rec = if let Some(ref sid) = q.server_id {
        state.db.get_ca_registration(sid.trim()).ok().flatten()
    } else if let Some(ref gw) = q.gateway {
        state.db.get_ca_registration_by_gateway(gw.trim()).ok().flatten()
    } else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "missing_server_id_or_gateway" })),
        )
            .into_response();
    };
    match rec {
        Some(r) => Json(json!({ "ok": true, "found": true, "registration": r })).into_response(),
        None => Json(json!({ "ok": true, "found": false })).into_response(),
    }
}

#[derive(Deserialize)]
struct DirectoryDeleteReq {
    server_id: String,
}

async fn delete_directory_heartbeat(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(req): Json<DirectoryDeleteReq>,
) -> Response {
    if let Some(expected) = state
        .config
        .directory_secret
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let provided = headers
            .get("x-directory-secret")
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .unwrap_or("");
        if !crate::attestation::ct_eq_str(provided, expected) {
            return (
                StatusCode::UNAUTHORIZED,
                Json(json!({ "error": "invalid_directory_secret" })),
            )
                .into_response();
        }
    }
    let removed = state.remove_directory_server(&req.server_id).await;
    Json(json!({ "ok": true, "removed": removed })).into_response()
}

async fn get_directory_html(
    State(state): State<ServerState>,
    headers: HeaderMap,
) -> Html<String> {
    let base = root_url(&headers, &state);
    let now = ServerState::now_unix_secs();
    let servers = state.list_live_directory_servers(&base, now).await;
    let mut rows = String::new();
    for s in servers {
        let lock = if s.password_required { "🔒 Password" } else { "🌐 Open" };
        let trust = if s.verified == Some(true) || s.server_id == "self" {
            "🛡️ Trusted"
        } else {
            "Unverified"
        };
        rows.push_str(&format!(
            "<tr><td><strong>{}</strong> <small>({})</small></td><td>{}</td><td>{}/{}</td><td>{}</td><td><code>{}</code></td></tr>",
            html_escape(&s.name),
            trust,
            html_escape(&s.region),
            s.online_players,
            s.max_players,
            lock,
            html_escape(&s.gateway),
        ));
    }
    Html(format!(
        r#"<!doctype html><html><head><meta charset="utf-8"><title>Durango-CE Community Servers</title>
<style>body{{font-family:system-ui,sans-serif;background:#0f1419;color:#e6edf3;margin:2rem auto;max-width:960px;padding:0 1rem}}
h1{{margin-bottom:.25rem}}p.sub{{color:#8b949e;margin-top:0}}table{{width:100%;border-collapse:collapse;background:#161b22;border:1px solid #30363d;border-radius:8px;overflow:hidden}}
th,td{{padding:.75rem 1rem;border-bottom:1px solid #30363d;text-align:left}}th{{background:#1f2630;color:#9eb3c8}}code{{background:#0d1117;padding:.2rem .4rem;border-radius:4px}}</style></head>
<body><h1>Durango-CE Active Community Servers</h1>
<p class="sub">Live source-of-truth server directory (<code>/servers.json</code>) &middot; Auto-prunes offline servers after 90s &middot; <a href="https://durango-ce.com/wiki" target="_blank" style="color:#58a6ff">Wild Lands Wiki (durango-ce.com)</a></p>
<table><thead><tr><th>Server</th><th>Region</th><th>Players</th><th>Access</th><th>Gateway</th></tr></thead><tbody>{}</tbody></table></body></html>"#,
        rows
    ))
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

async fn admin_list_players(
    State(state): State<ServerState>,
    connect_info: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
) -> Response {
    if let Err(resp) = verify_admin_request(&state, connect_info, &headers) {
        return resp;
    }
    let now = ServerState::now_unix_secs();
    let live_snap: Vec<crate::state::LiveClient> = state
        .live_clients
        .read()
        .await
        .values()
        .cloned()
        .collect();
    let online_ids: Vec<String> = live_snap.iter().map(|c| c.entity_id.clone()).collect();
    let online_t_stones = state.db.get_t_stone_batch(&online_ids).unwrap_or_default();
    let online: Vec<Value> = live_snap
        .into_iter()
        .map(|c| {
            let t_stone = online_t_stones
                .get(&c.entity_id)
                .copied()
                .unwrap_or(crate::state::DEFAULT_STARTING_T_STONE);
            json!({
                "entity_id": c.entity_id,
                "owner_key": c.owner_key,
                "account_id": crate::state::format_account_tag(&c.owner_key),
                "account_tag": crate::state::format_account_tag(&c.owner_key),
                "name": c.name,
                "level": c.level,
                "region_id": c.region_id,
                "region_code": crate::state::format_region_code(&c.region_id),
                "region_label": crate::state::region_display_name(&c.region_id),
                "ip": c.peer_ip,
                "pos_x": c.pos_x,
                "pos_y": c.pos_y,
                "life": c.life,
                "energy": c.energy,
                "fatigue": c.fatigue,
                "is_resting": c.is_resting,
                "t_stone": t_stone,
            })
        })
        .collect();
    let recent_rows = state.db.list_recent_characters(100).unwrap_or_default();
    let recent_ids: Vec<String> = recent_rows.iter().map(|r| r.entity_id.clone()).collect();
    let recent_t_stones = state.db.get_t_stone_batch(&recent_ids).unwrap_or_default();
    let recent: Vec<Value> = recent_rows
        .into_iter()
        .map(|r| {
            let t_stone = recent_t_stones
                .get(&r.entity_id)
                .copied()
                .unwrap_or(crate::state::DEFAULT_STARTING_T_STONE);
            json!({
                "entity_id": r.entity_id,
                "owner_key": r.owner_key,
                "account_id": crate::state::format_account_tag(&r.owner_key),
                "account_tag": crate::state::format_account_tag(&r.owner_key),
                "name": r.name,
                "level": r.level,
                "region_id": r.region_id,
                "region_code": crate::state::format_region_code(&r.region_id),
                "region_label": crate::state::region_display_name(&r.region_id),
                "last_ip": r.last_ip,
                "disconnected_at": r.disconnected_at,
                "t_stone": t_stone,
            })
        })
        .collect();
    let uptime_secs = (now - state.started_at).max(0.0) as u64;
    Json(json!({
        "ok": true,
        "server_time": now,
        "uptime_secs": uptime_secs,
        "online": online,
        "recent": recent
    }))
    .into_response()
}

#[derive(Deserialize)]
struct AdminLogsQuery {
    category: Option<String>,
    q: Option<String>,
    limit: Option<usize>,
}

async fn admin_list_logs(
    State(state): State<ServerState>,
    connect_info: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
    Query(q): Query<AdminLogsQuery>,
) -> Response {
    if let Err(resp) = verify_admin_request(&state, connect_info, &headers) {
        return resp;
    }
    let rows = state
        .db
        .list_audit_logs(
            q.category.as_deref(),
            q.q.as_deref(),
            q.limit.unwrap_or(150),
        )
        .unwrap_or_default();
    let logs: Vec<Value> = rows
        .into_iter()
        .map(|l| {
            let region_label = if l.region_id.is_empty() {
                String::new()
            } else {
                crate::state::region_display_name(&l.region_id)
            };
            let region_code = crate::state::format_region_code(&l.region_id);
            json!({
                "id": l.id,
                "ts": l.ts,
                "category": l.category,
                "actor": l.actor,
                "actor_ip": l.actor_ip,
                "region_id": l.region_id,
                "region_code": region_code,
                "region_label": region_label,
                "summary": l.summary
            })
        })
        .collect();
    Json(json!({ "ok": true, "logs": logs })).into_response()
}

async fn admin_list_bans(
    State(state): State<ServerState>,
    connect_info: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
) -> Response {
    if let Err(resp) = verify_admin_request(&state, connect_info, &headers) {
        return resp;
    }
    let now = ServerState::now_unix_secs();
    let bans = state.db.list_active_bans(now).unwrap_or_default();
    Json(json!({ "ok": true, "bans": bans })).into_response()
}

#[derive(Deserialize)]
struct AdminAddBanReq {
    ban_type: String,
    target: String,
    reason: Option<String>,
    duration_hours: Option<f64>,
    include_ip: Option<bool>,
}

async fn admin_add_ban(
    State(state): State<ServerState>,
    connect_info: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
    Json(req): Json<AdminAddBanReq>,
) -> Response {
    if let Err(resp) = verify_admin_request(&state, connect_info, &headers) {
        return resp;
    }
    let now = ServerState::now_unix_secs();
    let bt = req.ban_type.trim().to_ascii_lowercase();
    let target = req.target.trim();
    if target.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "empty_target" })),
        )
            .into_response();
    }
    let reason = req.reason.as_deref().unwrap_or("").trim();
    let expires_at = req
        .duration_hours
        .filter(|&h| h.is_finite() && h > 0.0)
        .map(|h| now + h * 3600.0);

    let mut created_ids = Vec::new();
    let mut kicked = 0usize;

    match bt.as_str() {
        "character" | "name" => {
            if let Ok(Some(ch)) = state.db.resolve_character_by_name_or_id(target) {
                if let Ok(id) = state
                    .db
                    .add_ban("account", &ch.owner_key, reason, "admin", now, expires_at)
                {
                    created_ids.push(id);
                }
                if let Ok(id) = state
                    .db
                    .add_ban("entity", &ch.entity_id, reason, "admin", now, expires_at)
                {
                    created_ids.push(id);
                }
                if req.include_ip.unwrap_or(false) && !ch.last_ip.is_empty() {
                    if let Ok(id) = state
                        .db
                        .add_ban("ip", &ch.last_ip, reason, "admin", now, expires_at)
                    {
                        created_ids.push(id);
                    }
                    kicked += state.kick_by_ip(&ch.last_ip).await;
                }
                {
                    let mut sessions = state.sessions.write().await;
                    sessions.retain(|_, s| !s.owner_key.eq_ignore_ascii_case(&ch.owner_key));
                }
                let _ = state.db.delete_sessions_for_owner(&ch.owner_key);
                kicked += state.kick_by_owner(&ch.owner_key).await;
            } else if let Ok(id) = state
                .db
                .add_ban("name", target, reason, "admin", now, expires_at)
            {
                created_ids.push(id);
            }
        }
        "account" => {
            let canon_target = crate::state::canonical_account_id(target)
                .unwrap_or_else(|| target.to_string());
            if let Ok(id) = state
                .db
                .add_ban("account", &canon_target, reason, "admin", now, expires_at)
            {
                created_ids.push(id);
            }
            {
                let mut sessions = state.sessions.write().await;
                sessions.retain(|_, s| !s.owner_key.eq_ignore_ascii_case(&canon_target));
            }
            let _ = state.db.delete_sessions_for_owner(&canon_target);
            kicked += state.kick_by_owner(&canon_target).await;
        }
        "entity" => {
            if let Ok(id) = state
                .db
                .add_ban("entity", target, reason, "admin", now, expires_at)
            {
                created_ids.push(id);
            }
            {
                let mut sessions = state.sessions.write().await;
                sessions.retain(|_, s| s.entity_id != target);
            }
            let _ = state.db.delete_sessions_for_entity(target);
            if state.kick_by_entity(target).await {
                kicked += 1;
            }
        }
        "ip" | "cidr" => {
            if let Ok(id) = state
                .db
                .add_ban("ip", target, reason, "admin", now, expires_at)
            {
                created_ids.push(id);
            }
            kicked += state.kick_by_ip(target).await;
        }
        "mute" => {
            let resolved = state
                .db
                .resolve_character_by_name_or_id(target)
                .ok()
                .flatten()
                .map(|c| c.owner_key)
                .unwrap_or_else(|| {
                    crate::state::canonical_account_id(target).unwrap_or_else(|| target.to_string())
                });
            if let Ok(id) = state
                .db
                .add_ban("mute", &resolved, reason, "admin", now, expires_at)
            {
                created_ids.push(id);
            }
        }
        _ => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": "invalid_ban_type (use account|character|entity|ip|mute)" })),
            )
                .into_response();
        }
    }

    tracing::info!(ban_type = %bt, %target, kicked, "Admin added ban rule");
    state.db.log_audit(
        now,
        "MODERATION",
        "admin",
        "",
        "",
        &format!("Added {bt} rule for '{target}' (kicked {kicked}, reason: {reason})"),
    );
    Json(json!({
        "ok": true,
        "created_ids": created_ids,
        "kicked": kicked
    }))
    .into_response()
}

async fn admin_delete_ban(
    State(state): State<ServerState>,
    connect_info: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<i64>,
) -> Response {
    if let Err(resp) = verify_admin_request(&state, connect_info, &headers) {
        return resp;
    }
    let removed = state.db.remove_ban_by_id(id).unwrap_or(false);
    if removed {
        state.db.log_audit(
            ServerState::now_unix_secs(),
            "MODERATION",
            "admin",
            "",
            "",
            &format!("Removed ban rule #{id}"),
        );
    }
    Json(json!({ "ok": true, "removed": removed })).into_response()
}

#[derive(Deserialize)]
struct AdminKickReq {
    target: String,
}

async fn admin_kick_player(
    State(state): State<ServerState>,
    connect_info: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
    Json(req): Json<AdminKickReq>,
) -> Response {
    if let Err(resp) = verify_admin_request(&state, connect_info, &headers) {
        return resp;
    }
    let target = req.target.trim();
    let mut kicked = 0usize;
    if state.kick_by_entity(target).await {
        kicked += 1;
    } else if let Ok(Some(ch)) = state.db.resolve_character_by_name_or_id(target) {
        kicked += state.kick_by_owner(&ch.owner_key).await;
    } else {
        kicked += state.kick_by_owner(target).await;
    }
    state.db.log_audit(
        ServerState::now_unix_secs(),
        "MODERATION",
        "admin",
        "",
        "",
        &format!("Kicked '{target}' ({kicked} session(s) disconnected)"),
    );
    Json(json!({ "ok": true, "kicked": kicked })).into_response()
}

async fn admin_get_config(
    State(state): State<ServerState>,
    connect_info: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
) -> Response {
    if let Err(resp) = verify_admin_request(&state, connect_info, &headers) {
        return resp;
    }
    Json(json!({
        "ok": true,
        "server_name": state.effective_server_name(),
        "region": state.config.region_tag,
        "max_players": state.config.max_players,
        "password_required": state.effective_join_password().is_some(),
        "notice": state.effective_notice()
    }))
    .into_response()
}

#[derive(Deserialize)]
struct AdminUpdateConfigReq {
    server_name: Option<String>,
    join_password: Option<String>,
    notice: Option<String>,
}

async fn admin_update_config(
    State(state): State<ServerState>,
    connect_info: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
    Json(req): Json<AdminUpdateConfigReq>,
) -> Response {
    if let Err(resp) = verify_admin_request(&state, connect_info, &headers) {
        return resp;
    }
    let now = ServerState::now_unix_secs();
    let mut changes = Vec::new();
    if let Some(name) = req.server_name {
        let _ = state.db.set_setting("server_name", name.trim(), now);
        changes.push(format!("name='{}'", name.trim()));
    }
    if let Some(pw) = req.join_password {
        let trimmed = pw.trim();
        let _ = state.db.set_setting("join_password", trimmed, now);
        if !trimmed.is_empty() {
            let mut sessions = state.sessions.write().await;
            for s in sessions.values_mut() {
                s.password_ok = false;
            }
            drop(sessions);
            let _ = state.db.invalidate_all_session_passwords();
            changes.push("join_password=ENABLED".into());
        } else {
            changes.push("join_password=OPEN".into());
        }
    }
    if let Some(notice) = req.notice {
        let _ = state.db.set_setting("notice", &notice, now);
        changes.push("notice updated".into());
    }
    if !changes.is_empty() {
        state.db.log_audit(
            now,
            "SERVER",
            "admin",
            "",
            "",
            &format!("Updated server settings: {}", changes.join(", ")),
        );
    }
    Json(json!({
        "ok": true,
        "server_name": state.effective_server_name(),
        "password_required": state.effective_join_password().is_some(),
        "notice": state.effective_notice()
    }))
    .into_response()
}

async fn admin_remove_directory_server(
    State(state): State<ServerState>,
    connect_info: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
    AxumPath(server_id): AxumPath<String>,
) -> Response {
    if let Err(resp) = verify_admin_request(&state, connect_info, &headers) {
        return resp;
    }
    let removed = state.remove_directory_server(&server_id).await;
    Json(json!({ "ok": true, "removed": removed })).into_response()
}

#[derive(Deserialize, Default)]
struct AdminCaDecisionReq {
    reason: Option<String>,
}

async fn admin_list_ca_requests(
    State(state): State<ServerState>,
    connect_info: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
) -> Response {
    if let Err(resp) = verify_admin_request(&state, connect_info, &headers) {
        return resp;
    }
    let requests = state.db.list_ca_registrations().unwrap_or_default();
    Json(json!({
        "ok": true,
        "role": state.config.role.as_str(),
        "ca_auto_approve": state.config.ca_auto_approve_attested,
        "requests": requests
    }))
    .into_response()
}

async fn admin_approve_ca_request(
    State(state): State<ServerState>,
    connect_info: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
    AxumPath(server_id): AxumPath<String>,
    body: Bytes,
) -> Response {
    if let Err(resp) = verify_admin_request(&state, connect_info, &headers) {
        return resp;
    }
    let req: AdminCaDecisionReq = serde_json::from_slice(&body).unwrap_or_default();
    let Some(existing) = state.db.get_ca_registration(&server_id).ok().flatten() else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "ca_request_not_found" })),
        )
            .into_response();
    };
    let now = ServerState::now_unix_secs();
    let reason = req
        .reason
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("approved_by_ca_owner");
    let _ = state
        .db
        .set_ca_registration_status(&server_id, "approved", reason, now);
    state
        .upsert_directory_server(DirectoryServerEntry {
            server_id: existing.server_id.clone(),
            name: existing.name.clone(),
            gateway: existing.gateway.clone(),
            region: existing.region.clone(),
            online_players: 0,
            max_players: 50,
            password_required: false,
            pvp_enabled: false,
            verified: Some(true),
            official: state.is_official_gateway(&existing.gateway),
            version: crate::state::SERVER_VERSION.to_string(),
            last_seen_at: now,
        })
        .await;
    state.db.log_audit(
        now,
        "ca_approve",
        &server_id,
        "",
        "",
        &format!("CA owner approved server '{}' ({}): {}", existing.name, existing.gateway, reason),
    );
    Json(json!({ "ok": true, "server_id": server_id, "status": "approved" })).into_response()
}

async fn admin_reject_ca_request(
    State(state): State<ServerState>,
    connect_info: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
    AxumPath(server_id): AxumPath<String>,
    body: Bytes,
) -> Response {
    if let Err(resp) = verify_admin_request(&state, connect_info, &headers) {
        return resp;
    }
    let req: AdminCaDecisionReq = serde_json::from_slice(&body).unwrap_or_default();
    let now = ServerState::now_unix_secs();
    let reason = req
        .reason
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("rejected_by_ca_owner");
    let updated = state
        .db
        .set_ca_registration_status(&server_id, "rejected", reason, now)
        .unwrap_or(false);
    let _ = state.remove_directory_server(&server_id).await;
    if !updated {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "ca_request_not_found" })),
        )
            .into_response();
    }
    state.db.log_audit(
        now,
        "ca_reject",
        &server_id,
        "",
        "",
        &format!("CA owner rejected/revoked server '{}': {}", server_id, reason),
    );
    Json(json!({ "ok": true, "server_id": server_id, "status": "rejected" })).into_response()
}

async fn admin_list_bots(
    State(state): State<ServerState>,
    connect_info: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
) -> Response {
    if let Err(resp) = verify_admin_request(&state, connect_info, &headers) {
        return resp;
    }
    let bots = state.bot_manager.list_bots(&state).await;
    Json(json!({
        "ok": true,
        "max_bots": state.bot_manager.max_bots,
        "hibernate_empty_regions": state.bot_manager.hibernate_empty_regions,
        "bots": bots
    }))
    .into_response()
}

async fn admin_spawn_bot(
    State(state): State<ServerState>,
    connect_info: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if let Err(resp) = verify_admin_request(&state, connect_info, &headers) {
        return resp;
    }
    let req: crate::bots::SpawnBotRequest = if body.is_empty() {
        crate::bots::SpawnBotRequest {
            name: None,
            archetype: None,
            gender: None,
            job: None,
            starter_outfit: None,
            model_info: None,
        }
    } else {
        match serde_json::from_slice(&body) {
            Ok(v) => v,
            Err(e) => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "ok": false, "error": format!("invalid json: {e}") })),
                )
                    .into_response();
            }
        }
    };
    match state.bot_manager.spawn_new_bot(&state, req).await {
        Ok(bot) => Json(json!({ "ok": true, "bot": bot })).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": e })),
        )
            .into_response(),
    }
}

async fn admin_respawn_bot(
    State(state): State<ServerState>,
    connect_info: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> Response {
    if let Err(resp) = verify_admin_request(&state, connect_info, &headers) {
        return resp;
    }
    match state.bot_manager.respawn_bot(&state, &id).await {
        Ok(bot) => Json(json!({ "ok": true, "bot": bot })).into_response(),
        Err(e) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "ok": false, "error": e })),
        )
            .into_response(),
    }
}

async fn admin_despawn_bot(
    State(state): State<ServerState>,
    connect_info: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> Response {
    if let Err(resp) = verify_admin_request(&state, connect_info, &headers) {
        return resp;
    }
    match state.bot_manager.despawn_bot(&state, &id).await {
        Ok(bot) => Json(json!({ "ok": true, "bot": bot })).into_response(),
        Err(e) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "ok": false, "error": e })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct AdminSnapshotQuery {
    category: Option<String>,
    q: Option<String>,
    limit: Option<usize>,
    range_secs: Option<u64>,
    from: Option<f64>,
    to: Option<f64>,
    max_points: Option<usize>,
}

struct AdminStatsPayload {
    json: Value,
    items_gathered_human: i64,
    items_gathered_bot: i64,
    items_crafted_human: i64,
    items_crafted_bot: i64,
    structures_built_human: i64,
    structures_built_bot: i64,
    dinos_killed_human: i64,
    dinos_killed_bot: i64,
    dinos_spawned_total: i64,
    dinos_live_alive: i64,
    dinos_live_dead: i64,
    t_stone_human_total: i64,
    t_stone_bot_total: i64,
    t_stone_market_volume: i64,
    market_trades_count: i64,
    items_decayed_destroyed: i64,
    buildings_decayed_destroyed: i64,
    island_dinos: Vec<(String, String, i64)>,
}

async fn build_admin_stats(
    state: &ServerState,
    clients_snap: &[crate::state::LiveClient],
    bot_ids: &std::collections::HashSet<String>,
    now: f64,
) -> AdminStatsPayload {
    let db = state.db.clone();
    let db_stats = tokio::task::spawn_blocking(move || db.query_admin_statistics(now))
        .await
        .unwrap_or_default();
    let ctr = |k: &str| db_stats.counters.get(k).copied().unwrap_or(0);

    let mut online_human: i64 = 0;
    let mut online_bot: i64 = 0;
    let mut online_by_region: HashMap<String, (i64, i64)> = HashMap::new();
    for c in clients_snap {
        let is_bot = bot_ids.contains(&c.entity_id) || c.name.starts_with("[Bot]");
        let entry = online_by_region.entry(c.region_id.clone()).or_insert((0, 0));
        if is_bot {
            online_bot += 1;
            entry.1 += 1;
        } else {
            online_human += 1;
            entry.0 += 1;
        }
    }

    #[derive(Default)]
    struct DinoAgg {
        total: i64,
        alive: i64,
        dead: i64,
        aggressive: i64,
        docile: i64,
        species: HashMap<String, i64>,
    }
    let mut dino_by_region: HashMap<String, DinoAgg> = HashMap::new();
    let mut dinos_live_total: i64 = 0;
    let mut dinos_live_alive: i64 = 0;
    let mut dinos_live_dead: i64 = 0;
    let mut dinos_live_aggressive: i64 = 0;
    {
        let animals = state.animals.read().await;
        for a in animals.values() {
            if a.butchered {
                continue;
            }
            dinos_live_total += 1;
            let agg = dino_by_region.entry(a.region_id.clone()).or_default();
            agg.total += 1;
            if a.is_alive {
                dinos_live_alive += 1;
                agg.alive += 1;
            } else {
                dinos_live_dead += 1;
                agg.dead += 1;
            }
            if a.is_aggressive {
                dinos_live_aggressive += 1;
                agg.aggressive += 1;
            } else {
                agg.docile += 1;
            }
            *agg.species.entry(a.name.clone()).or_insert(0) += 1;
        }
    }

    let mut region_keys: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    for meta in crate::state::KNOWN_REGION_TEMPLATES {
        region_keys.insert(meta.zone_code.to_string());
    }
    for rid in db_stats.island_db_stats.keys() {
        region_keys.insert(rid.clone());
    }
    for rid in online_by_region.keys() {
        region_keys.insert(rid.clone());
    }
    for rid in dino_by_region.keys() {
        region_keys.insert(rid.clone());
    }

    let mut islands: Vec<Value> = Vec::new();
    let mut island_dinos: Vec<(String, String, i64)> = Vec::new();
    for rid in region_keys {
        if rid.is_empty() {
            continue;
        }
        let label = crate::state::region_display_name(&rid);
        let (on_h, on_b) = online_by_region.get(&rid).copied().unwrap_or((0, 0));
        let dbs = db_stats.island_db_stats.get(&rid);
        let da = dino_by_region.get(&rid);
        let d_total = da.map_or(0, |x| x.total);
        let d_alive = da.map_or(0, |x| x.alive);
        let d_dead = da.map_or(0, |x| x.dead);
        let d_agg = da.map_or(0, |x| x.aggressive);
        let d_doc = da.map_or(0, |x| x.docile);
        let mut sp_vec: Vec<(String, i64)> = da
            .map(|x| x.species.iter().map(|(n, &c)| (n.clone(), c)).collect())
            .unwrap_or_default();
        sp_vec.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        sp_vec.truncate(3);
        let top_species: Vec<Value> = sp_vec
            .into_iter()
            .map(|(name, count)| json!({"name": name, "count": count}))
            .collect();

        if d_total > 0 {
            island_dinos.push((rid.clone(), label.clone(), d_alive));
        }

        let pl_h = dbs.map_or(0, |x| x.players_human);
        let pl_b = dbs.map_or(0, |x| x.players_bot);
        let st_cnt = dbs.map_or(0, |x| x.structures_count);
        let dom_cnt = dbs.map_or(0, |x| x.active_domains);
        let dep_cnt = dbs.map_or(0, |x| x.depleted_nodes);
        let sort_score = (on_h + on_b) * 1_000_000 + d_total * 10_000 + st_cnt * 100 + pl_h + pl_b;

        islands.push(json!({
            "region_id": rid,
            "region_label": label,
            "online_human": on_h,
            "online_bot": on_b,
            "players_human": pl_h,
            "players_bot": pl_b,
            "dinos_total": d_total,
            "dinos_alive": d_alive,
            "dinos_dead": d_dead,
            "dinos_aggressive": d_agg,
            "dinos_docile": d_doc,
            "top_species": top_species,
            "structures_count": st_cnt,
            "active_domains": dom_cnt,
            "depleted_nodes": dep_cnt,
            "_score": sort_score,
        }));
    }
    islands.sort_by(|a, b| {
        b["_score"]
            .as_i64()
            .unwrap_or(0)
            .cmp(&a["_score"].as_i64().unwrap_or(0))
            .then_with(|| {
                a["region_id"]
                    .as_str()
                    .unwrap_or("")
                    .cmp(b["region_id"].as_str().unwrap_or(""))
            })
    });

    let items_gathered_human = ctr("items_gathered_human");
    let items_gathered_bot = ctr("items_gathered_bot");
    let items_crafted_human = ctr("items_crafted_human");
    let items_crafted_bot = ctr("items_crafted_bot");
    let structures_built_human = ctr("structures_built_human");
    let structures_built_bot = ctr("structures_built_bot");
    let dinos_killed_human = ctr("dinos_killed_human");
    let dinos_killed_bot = ctr("dinos_killed_bot");
    let dinos_spawned_total = ctr("dinos_spawned_total");
    let items_decayed_destroyed = ctr("items_decayed_destroyed");
    let buildings_decayed_destroyed = ctr("buildings_decayed_destroyed");
    let t_stone_market_volume = ctr("t_stone_market_volume");
    let market_trades_count = ctr("market_trades_count");
    let t_stone_mail_granted = ctr("t_stone_mail_granted");
    let t_stone_spent_nonmarket = ctr("t_stone_spent_nonmarket");

    let starter_h_est = db_stats.characters_human * crate::state::DEFAULT_STARTING_T_STONE;
    let starter_b_est = db_stats.characters_bot * crate::state::DEFAULT_STARTING_T_STONE;

    let payload_json = json!({
        "summary": {
            "characters_human": db_stats.characters_human,
            "characters_bot": db_stats.characters_bot,
            "online_human": online_human,
            "online_bot": online_bot,
            "items_gathered_human": items_gathered_human,
            "items_gathered_bot": items_gathered_bot,
            "items_crafted_human": items_crafted_human,
            "items_crafted_bot": items_crafted_bot,
            "structures_built_human": structures_built_human,
            "structures_built_bot": structures_built_bot,
            "dinos_killed_human": dinos_killed_human,
            "dinos_killed_bot": dinos_killed_bot,
            "dinos_spawned_total": dinos_spawned_total,
            "dinos_live_total": dinos_live_total,
            "dinos_live_alive": dinos_live_alive,
            "dinos_live_dead": dinos_live_dead,
            "dinos_live_aggressive": dinos_live_aggressive,
            "items_decayed_destroyed": items_decayed_destroyed,
            "buildings_decayed_destroyed": buildings_decayed_destroyed,
        },
        "economy": {
            "t_stone_human_total": db_stats.t_stone_human_total,
            "t_stone_bot_total": db_stats.t_stone_bot_total,
            "t_stone_human_avg": db_stats.t_stone_human_avg,
            "t_stone_human_max": db_stats.t_stone_human_max,
            "t_stone_starter_human_est": starter_h_est,
            "t_stone_starter_bot_est": starter_b_est,
            "t_stone_market_volume": t_stone_market_volume,
            "market_trades_count": market_trades_count,
            "t_stone_mail_granted": t_stone_mail_granted,
            "t_stone_spent_nonmarket": t_stone_spent_nonmarket,
            "active_market_listings": db_stats.active_market_listings,
            "active_market_listed_value": db_stats.active_market_listed_value,
            "unclaimed_market_payouts": db_stats.unclaimed_market_payouts,
            "inventory_items_human": db_stats.inventory_items_human,
            "inventory_items_bot": db_stats.inventory_items_bot,
            "container_items_total": db_stats.container_items_total,
        },
        "progression": {
            "clans_total": db_stats.clans_total,
            "clan_members_total": db_stats.clan_members_total,
            "active_clan_researches": db_stats.active_clan_researches,
            "titles_unlocked_total": db_stats.titles_unlocked_total,
            "quests_completed_total": db_stats.quests_completed_total,
            "skills_learned_total": db_stats.skills_learned_total,
            "skill_researches_active": db_stats.skill_researches_active,
            "active_estates_total": db_stats.active_estates_total,
            "total_artifacts": db_stats.total_artifacts,
        },
        "islands": islands,
        "top_gathered": db_stats.top_gathered,
        "top_crafted": db_stats.top_crafted,
    });

    AdminStatsPayload {
        json: payload_json,
        items_gathered_human,
        items_gathered_bot,
        items_crafted_human,
        items_crafted_bot,
        structures_built_human,
        structures_built_bot,
        dinos_killed_human,
        dinos_killed_bot,
        dinos_spawned_total,
        dinos_live_alive,
        dinos_live_dead,
        t_stone_human_total: db_stats.t_stone_human_total,
        t_stone_bot_total: db_stats.t_stone_bot_total,
        t_stone_market_volume,
        market_trades_count,
        items_decayed_destroyed,
        buildings_decayed_destroyed,
        island_dinos,
    }
}

async fn admin_snapshot(
    State(state): State<ServerState>,
    connect_info: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
    Query(q): Query<AdminSnapshotQuery>,
) -> Response {
    if let Err(resp) = verify_admin_request(&state, connect_info, &headers) {
        return resp;
    }
    state.sample_metrics().await;
    let now = ServerState::now_unix_secs();
    let base = root_url(&headers, &state);
    let (window_from, window_to) = match (q.from, q.to) {
        (Some(f), Some(t)) if f.is_finite() && t.is_finite() && t > f => {
            let wt = t.min(now + 2.0);
            let wf = f.max(wt - 86_400.0).min(wt - 5.0);
            (wf, wt)
        }
        _ => {
            let range_secs = q.range_secs.unwrap_or(300).clamp(60, 86_400) as f64;
            (now - range_secs, now)
        }
    };
    let max_points = q.max_points.unwrap_or(420).clamp(60, 1200);

    let live_snap: Vec<crate::state::LiveClient> = state
        .live_clients
        .read()
        .await
        .values()
        .cloned()
        .collect();
    let online_ids: Vec<String> = live_snap.iter().map(|c| c.entity_id.clone()).collect();
    let online_t_stones = state.db.get_t_stone_batch(&online_ids).unwrap_or_default();
    let bot_entity_ids = state.db.list_bot_entity_ids().unwrap_or_default();
    let stats_payload = build_admin_stats(&state, &live_snap, &bot_entity_ids, now).await;
    let online: Vec<Value> = live_snap
        .into_iter()
        .map(|c| {
            let t_stone = online_t_stones
                .get(&c.entity_id)
                .copied()
                .unwrap_or(crate::state::DEFAULT_STARTING_T_STONE);
            let is_bot = bot_entity_ids.contains(&c.entity_id) || c.name.starts_with("[Bot]");
            json!({
                "entity_id": c.entity_id,
                "owner_key": c.owner_key,
                "account_id": crate::state::format_account_tag(&c.owner_key),
                "account_tag": crate::state::format_account_tag(&c.owner_key),
                "name": c.name,
                "is_bot": is_bot,
                "level": c.level,
                "region_id": c.region_id,
                "region_code": crate::state::format_region_code(&c.region_id),
                "region_label": crate::state::region_display_name(&c.region_id),
                "ip": c.peer_ip,
                "tile_x": (c.pos_x / 200.0).round() as i32,
                "tile_y": (c.pos_y / 200.0).round() as i32,
                "life": c.life,
                "energy": c.energy,
                "fatigue": c.fatigue,
                "is_resting": c.is_resting,
                "t_stone": t_stone,
            })
        })
        .collect();

    let recent_rows = state.db.list_recent_characters(100).unwrap_or_default();
    let recent_ids: Vec<String> = recent_rows.iter().map(|r| r.entity_id.clone()).collect();
    let recent_t_stones = state.db.get_t_stone_batch(&recent_ids).unwrap_or_default();
    let recent: Vec<Value> = recent_rows
        .into_iter()
        .map(|r| {
            let t_stone = recent_t_stones
                .get(&r.entity_id)
                .copied()
                .unwrap_or(crate::state::DEFAULT_STARTING_T_STONE);
            let is_bot = bot_entity_ids.contains(&r.entity_id) || r.name.starts_with("[Bot]");
            json!({
                "entity_id": r.entity_id,
                "owner_key": r.owner_key,
                "account_id": crate::state::format_account_tag(&r.owner_key),
                "account_tag": crate::state::format_account_tag(&r.owner_key),
                "name": r.name,
                "is_bot": is_bot,
                "level": r.level,
                "region_id": r.region_id,
                "region_code": crate::state::format_region_code(&r.region_id),
                "region_label": crate::state::region_display_name(&r.region_id),
                "last_ip": r.last_ip,
                "disconnected_at": r.disconnected_at,
                "t_stone": t_stone,
            })
        })
        .collect();

    let bans = state.db.list_active_bans(now).unwrap_or_default();
    let directory = state.list_live_directory_servers(&base, now).await;
    let ca_requests = state.db.list_ca_registrations().unwrap_or_default();
    let logs: Vec<Value> = state
        .db
        .list_audit_logs(
            q.category.as_deref(),
            q.q.as_deref(),
            q.limit.unwrap_or(150),
        )
        .unwrap_or_default()
        .into_iter()
        .map(|l| {
            let region_label = if l.region_id.is_empty() {
                String::new()
            } else {
                crate::state::region_display_name(&l.region_id)
            };
            json!({
                "id": l.id,
                "ts": l.ts,
                "category": l.category,
                "actor": l.actor,
                "actor_ip": l.actor_ip,
                "region_id": l.region_id,
                "region_code": crate::state::format_region_code(&l.region_id),
                "region_label": region_label,
                "summary": l.summary
            })
        })
        .collect();

    let (metrics, metrics_step_secs, metrics_raw_count) = state
        .query_metrics(window_from, window_to, max_points)
        .await;
    let sessions_count = state.sessions.read().await.len();
    let uptime_secs = (now - state.started_at).max(0.0) as u64;
    let db_disk = state.db.clone();
    let (log_archives, log_disk_bytes) = tokio::task::spawn_blocking(move || db_disk.audit_disk_stats())
        .await
        .unwrap_or((0, 0));

    let bots = state.bot_manager.list_bots(&state).await;
    Json(json!({
        "ok": true,
        "server_time": now,
        "started_at": state.started_at,
        "uptime_secs": uptime_secs,
        "window_from": window_from,
        "window_to": window_to,
        "metrics_step_secs": metrics_step_secs,
        "metrics_raw_count": metrics_raw_count,
        "sessions_count": sessions_count,
        "log_archives": log_archives,
        "log_disk_bytes": log_disk_bytes,
        "config": {
            "role": state.config.role.as_str(),
            "ca_auto_approve": state.config.ca_auto_approve_attested,
            "server_name": state.effective_server_name(),
            "region": state.config.region_tag,
            "max_players": state.config.max_players,
            "max_bots": state.bot_manager.max_bots,
            "password_required": state.effective_join_password().is_some(),
            "notice": state.effective_notice(),
        },
        "online": online,
        "recent": recent,
        "bots": bots,
        "bans": bans,
        "directory": directory,
        "ca_requests": ca_requests,
        "logs": logs,
        "metrics": metrics,
        "statistics": stats_payload.json,
    }))
    .into_response()
}

fn prom_escape(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', " ")
}

async fn get_prometheus_metrics(
    State(state): State<ServerState>,
    connect_info: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
) -> Response {
    if let Err(resp) = verify_admin_request(&state, connect_info, &headers) {
        return resp;
    }
    let now = ServerState::now_unix_secs();
    let clients_snap: Vec<crate::state::LiveClient> = state
        .live_clients
        .read()
        .await
        .values()
        .cloned()
        .collect();
    let online = clients_snap.len();
    let bot_ids = state.db.list_bot_entity_ids().unwrap_or_default();
    let online_bots = clients_snap
        .iter()
        .filter(|c| bot_ids.contains(&c.entity_id) || c.name.starts_with("[Bot]"))
        .count();
    let online_humans = online.saturating_sub(online_bots);
    let bots_persisted = state.db.list_bot_profiles().map_or(0, |v| v.len());
    let resting = clients_snap.iter().filter(|c| c.is_resting).count();
    let sessions = state.sessions.read().await.len();
    let known = state.db.count_characters().unwrap_or(0);
    let bans = state.db.count_active_bans(now).unwrap_or(0);
    let recent_logs = state.db.list_audit_logs(None, None, 500).unwrap_or_default();
    let events_1m = recent_logs.iter().filter(|l| now - l.ts <= 60.0).count();
    let uptime = (now - state.started_at).max(0.0);
    let db_disk = state.db.clone();
    let (archives, log_bytes) = tokio::task::spawn_blocking(move || db_disk.audit_disk_stats())
        .await
        .unwrap_or((0, 0));
    let pw_req = usize::from(state.effective_join_password().is_some());

    let mut body = format!(
        "# HELP durango_players_online Currently connected players\n\
         # TYPE durango_players_online gauge\n\
         durango_players_online {online}\n\
         # HELP durango_players_online_by_kind Connected survivors split by human vs AI bot\n\
         # TYPE durango_players_online_by_kind gauge\n\
         durango_players_online_by_kind{{kind=\"human\"}} {online_humans}\n\
         durango_players_online_by_kind{{kind=\"bot\"}} {online_bots}\n\
         # HELP durango_bots_persisted_total Persisted AI bot characters in SQLite\n\
         # TYPE durango_bots_persisted_total gauge\n\
         durango_bots_persisted_total {bots_persisted}\n\
         # HELP durango_players_resting Currently resting players\n\
         # TYPE durango_players_resting gauge\n\
         durango_players_resting {resting}\n\
         # HELP durango_sessions_active Active authenticated sessions\n\
         # TYPE durango_sessions_active gauge\n\
         durango_sessions_active {sessions}\n\
         # HELP durango_characters_known Total persisted characters\n\
         # TYPE durango_characters_known gauge\n\
         durango_characters_known {known}\n\
         # HELP durango_bans_active Active ban and mute rules\n\
         # TYPE durango_bans_active gauge\n\
         durango_bans_active {bans}\n\
         # HELP durango_password_required Whether join password gate is enabled (1=yes, 0=open)\n\
         # TYPE durango_password_required gauge\n\
         durango_password_required {pw_req}\n\
         # HELP durango_audit_events_1m Audit events recorded in the last 60s\n\
         # TYPE durango_audit_events_1m gauge\n\
         durango_audit_events_1m {events_1m}\n\
         # HELP durango_audit_log_bytes Total audit log bytes on disk (active + gzipped archives)\n\
         # TYPE durango_audit_log_bytes gauge\n\
         durango_audit_log_bytes {log_bytes}\n\
         # HELP durango_audit_archives_count Rotated gzipped audit log archives\n\
         # TYPE durango_audit_archives_count gauge\n\
         durango_audit_archives_count {archives}\n\
         # HELP durango_uptime_seconds Server process uptime in seconds\n\
         # TYPE durango_uptime_seconds counter\n\
         durango_uptime_seconds {uptime:.1}\n\
         # HELP durango_audit_events_window Recent audit events by category\n\
         # TYPE durango_audit_events_window gauge\n"
    );

    for cat in [
        "SERVER",
        "AUTH",
        "WORLD",
        "GATHER",
        "CRAFT",
        "BUILD",
        "DOMAIN",
        "COMBAT",
        "SURVIVAL",
        "EQUIP",
        "ITEM",
        "SKILL",
        "SOCIAL",
        "MARKET",
        "CHAT",
        "MODERATION",
    ] {
        let cnt = recent_logs
            .iter()
            .filter(|l| l.category.eq_ignore_ascii_case(cat))
            .count();
        body.push_str(&format!(
            "durango_audit_events_window{{category=\"{cat}\"}} {cnt}\n"
        ));
    }

    let client_ids: Vec<String> = clients_snap.iter().map(|c| c.entity_id.clone()).collect();
    let t_stones = state.db.get_t_stone_batch(&client_ids).unwrap_or_default();
    let player_rows: Vec<(String, i32, f32, f32, f32, i64)> = clients_snap
        .iter()
        .map(|c| {
            let name = prom_escape(&c.name);
            let acct = prom_escape(&c.owner_key);
            let zone = prom_escape(&c.region_id);
            let ip = prom_escape(&c.peer_ip);
            let t_stone = t_stones
                .get(&c.entity_id)
                .copied()
                .unwrap_or(crate::state::DEFAULT_STARTING_T_STONE);
            let labels = format!("name=\"{name}\",account=\"{acct}\",zone=\"{zone}\",ip=\"{ip}\"");
            (labels, c.level, c.life, c.fatigue, c.energy, t_stone)
        })
        .collect();

    body.push_str("# HELP durango_player_level Online player level\n# TYPE durango_player_level gauge\n");
    for (labels, level, _, _, _, _) in &player_rows {
        body.push_str(&format!("durango_player_level{{{labels}}} {level}\n"));
    }
    body.push_str("# HELP durango_player_life Online player HP\n# TYPE durango_player_life gauge\n");
    for (labels, _, life, _, _, _) in &player_rows {
        body.push_str(&format!("durango_player_life{{{labels}}} {life:.1}\n"));
    }
    body.push_str("# HELP durango_player_fatigue Online player Fatigue\n# TYPE durango_player_fatigue gauge\n");
    for (labels, _, _, fatigue, _, _) in &player_rows {
        body.push_str(&format!("durango_player_fatigue{{{labels}}} {fatigue:.1}\n"));
    }
    body.push_str("# HELP durango_player_energy Online player Energy\n# TYPE durango_player_energy gauge\n");
    for (labels, _, _, _, energy, _) in &player_rows {
        body.push_str(&format!("durango_player_energy{{{labels}}} {energy:.1}\n"));
    }
    body.push_str("# HELP durango_player_t_stone Online player T-Stone balance\n# TYPE durango_player_t_stone gauge\n");
    for (labels, _, _, _, _, t_stone) in &player_rows {
        body.push_str(&format!("durango_player_t_stone{{{labels}}} {t_stone}\n"));
    }

    let stats_prom = build_admin_stats(&state, &clients_snap, &bot_ids, now).await;
    body.push_str(&format!(
        "# HELP durango_items_gathered_total Lifetime items gathered split by actor kind\n\
         # TYPE durango_items_gathered_total counter\n\
         durango_items_gathered_total{{kind=\"human\"}} {}\n\
         durango_items_gathered_total{{kind=\"bot\"}} {}\n\
         # HELP durango_items_crafted_total Lifetime items crafted split by actor kind\n\
         # TYPE durango_items_crafted_total counter\n\
         durango_items_crafted_total{{kind=\"human\"}} {}\n\
         durango_items_crafted_total{{kind=\"bot\"}} {}\n\
         # HELP durango_structures_built_total Lifetime structures completed split by actor kind\n\
         # TYPE durango_structures_built_total counter\n\
         durango_structures_built_total{{kind=\"human\"}} {}\n\
         durango_structures_built_total{{kind=\"bot\"}} {}\n\
         # HELP durango_dinos_killed_total Lifetime wildlife kills split by actor kind\n\
         # TYPE durango_dinos_killed_total counter\n\
         durango_dinos_killed_total{{kind=\"human\"}} {}\n\
         durango_dinos_killed_total{{kind=\"bot\"}} {}\n\
         # HELP durango_dinos_spawned_total Lifetime wildlife spawns across islands\n\
         # TYPE durango_dinos_spawned_total counter\n\
         durango_dinos_spawned_total {}\n\
         # HELP durango_dinos_live Current loaded wildlife split by state\n\
         # TYPE durango_dinos_live gauge\n\
         durango_dinos_live{{state=\"alive\"}} {}\n\
         durango_dinos_live{{state=\"dead\"}} {}\n\
         # HELP durango_t_stone_circulating Total circulating T-Stone wallet balances\n\
         # TYPE durango_t_stone_circulating gauge\n\
         durango_t_stone_circulating{{kind=\"human\"}} {}\n\
         durango_t_stone_circulating{{kind=\"bot\"}} {}\n\
         # HELP durango_t_stone_market_volume_total Cumulative market T-Stone trade volume\n\
         # TYPE durango_t_stone_market_volume_total counter\n\
         durango_t_stone_market_volume_total {}\n\
         # HELP durango_market_trades_total Cumulative Island Market completed purchases\n\
         # TYPE durango_market_trades_total counter\n\
         durango_market_trades_total {}\n\
         # HELP durango_decay_destroyed_total Cumulative items & wilderness structures destroyed at 0 durability\n\
         # TYPE durango_decay_destroyed_total counter\n\
         durango_decay_destroyed_total{{kind=\"item\"}} {}\n\
         durango_decay_destroyed_total{{kind=\"building\"}} {}\n",
        stats_prom.items_gathered_human,
        stats_prom.items_gathered_bot,
        stats_prom.items_crafted_human,
        stats_prom.items_crafted_bot,
        stats_prom.structures_built_human,
        stats_prom.structures_built_bot,
        stats_prom.dinos_killed_human,
        stats_prom.dinos_killed_bot,
        stats_prom.dinos_spawned_total,
        stats_prom.dinos_live_alive,
        stats_prom.dinos_live_dead,
        stats_prom.t_stone_human_total,
        stats_prom.t_stone_bot_total,
        stats_prom.t_stone_market_volume,
        stats_prom.market_trades_count,
        stats_prom.items_decayed_destroyed,
        stats_prom.buildings_decayed_destroyed,
    ));
    if !stats_prom.island_dinos.is_empty() {
        body.push_str("# HELP durango_island_dinos_live Alive wildlife count per active island\n# TYPE durango_island_dinos_live gauge\n");
        for (rid, rlabel, cnt) in &stats_prom.island_dinos {
            body.push_str(&format!(
                "durango_island_dinos_live{{region=\"{}\",region_label=\"{}\"}} {}\n",
                prom_escape(rid),
                prom_escape(rlabel),
                cnt
            ));
        }
    }

    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "text/plain; version=0.0.4; charset=utf-8")],
        body,
    )
        .into_response()
}

async fn admin_export_logs(
    State(state): State<ServerState>,
    connect_info: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
    Query(q): Query<AdminLogsQuery>,
) -> Response {
    if let Err(resp) = verify_admin_request(&state, connect_info, &headers) {
        return resp;
    }
    let rows = state
        .db
        .list_audit_logs(q.category.as_deref(), q.q.as_deref(), 500)
        .unwrap_or_default();
    let mut out = String::new();
    for l in rows {
        if let Ok(line) = serde_json::to_string(&json!({
            "id": l.id,
            "ts": l.ts,
            "category": l.category,
            "actor": l.actor,
            "actor_ip": l.actor_ip,
            "region_id": l.region_id,
            "region_code": crate::state::format_region_code(&l.region_id),
            "summary": l.summary
        })) {
            out.push_str(&line);
            out.push('\n');
        }
    }
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "application/x-ndjson; charset=utf-8"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"durango-audit-logs.jsonl\"",
            ),
        ],
        out,
    )
        .into_response()
}

async fn get_admin_html() -> Html<&'static str> {
    Html(include_str!("admin_ui.html"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    fn test_state(http_bind: &str, admin_token: Option<&str>) -> ServerState {
        let cfg = ServerConfig {
            http_bind: http_bind.to_string(),
            tcp_bind: "127.0.0.1:0".to_string(),
            admin_token: admin_token.map(ToString::to_string),
            ..Default::default()
        };
        ServerState::new(cfg, 0).expect("state")
    }

    #[tokio::test]
    async fn enforces_http_body_limit_and_security_headers() {
        let app = build_http_router(test_state("127.0.0.1:8190", Some("adm-secret")));

        let oversized = vec![b'a'; HTTP_MAX_BODY_BYTES + 1024];
        let resp = app
            .clone()
            .oneshot(
                Request::post("/sessions")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(oversized))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::PAYLOAD_TOO_LARGE);

        let resp = app
            .oneshot(Request::get("/status").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(resp.headers()[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
        assert_eq!(resp.headers()[header::X_FRAME_OPTIONS], "DENY");
    }

    #[tokio::test]
    async fn rate_limits_auth_directory_and_admin_per_ip() {
        let app = build_http_router(test_state("127.0.0.1:8190", Some("adm-secret")));

        for i in 0..AUTH_RATE_LIMIT_PER_MIN {
            let r = app
                .clone()
                .oneshot(
                    Request::post("/accounts")
                        .header("x-forwarded-for", "198.51.100.10")
                        .body(Body::from(format!("account_id=user-acct-{i}")))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(r.status(), StatusCode::OK);
        }
        let blocked = app
            .clone()
            .oneshot(
                Request::post("/sessions")
                    .header("x-forwarded-for", "198.51.100.10")
                    .body(Body::from("account_id=user-acct-overflow"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(blocked.status(), StatusCode::TOO_MANY_REQUESTS);

        // Separate IP is unaffected
        let other_ip = app
            .clone()
            .oneshot(
                Request::post("/accounts")
                    .header("x-forwarded-for", "198.51.100.11")
                    .body(Body::from("account_id=user-acct-other"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(other_ip.status(), StatusCode::OK);

        // Directory rate limit
        for _ in 0..DIRECTORY_RATE_LIMIT_PER_MIN {
            let r = app
                .clone()
                .oneshot(
                    Request::get("/api/directory/servers")
                        .header("x-forwarded-for", "198.51.100.12")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(r.status(), StatusCode::OK);
        }
        let dir_blocked = app
            .clone()
            .oneshot(
                Request::get("/api/directory/servers")
                    .header("x-forwarded-for", "198.51.100.12")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(dir_blocked.status(), StatusCode::TOO_MANY_REQUESTS);

        // Admin rate limit
        for _ in 0..ADMIN_RATE_LIMIT_PER_MIN {
            let r = app
                .clone()
                .oneshot(
                    Request::get("/admin/config")
                        .header("x-forwarded-for", "198.51.100.13")
                        .header("x-admin-token", "adm-secret")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(r.status(), StatusCode::OK);
        }
        let admin_blocked = app
            .oneshot(
                Request::get("/admin/config")
                    .header("x-forwarded-for", "198.51.100.13")
                    .header("x-admin-token", "adm-secret")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(admin_blocked.status(), StatusCode::TOO_MANY_REQUESTS);
    }

    #[tokio::test]
    async fn admin_fails_closed_non_locally_and_validates_cors_and_tokens() {
        // Non-local bind without DURANGO_ADMIN_TOKEN must fail closed even from localhost
        let non_local_app = build_http_router(test_state("0.0.0.0:8190", None));
        let r = non_local_app
            .oneshot(Request::get("/admin/config").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::FORBIDDEN);

        // Loopback bind without token must still reject proxy-forwarded headers and non-local IPs
        let local_no_tok = build_http_router(test_state("127.0.0.1:8190", None));
        for hdr in ["x-forwarded-for", "x-real-ip", "forwarded"] {
            let r = local_no_tok
                .clone()
                .oneshot(
                    Request::get("/admin/config")
                        .header(hdr, "127.0.0.1")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(r.status(), StatusCode::FORBIDDEN);
        }
        let ok_local = local_no_tok
            .oneshot(Request::get("/admin/config").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(ok_local.status(), StatusCode::OK);

        // Token auth + CORS validation
        let tok_app = build_http_router(test_state("0.0.0.0:8190", Some("top-secret-admin")));
        let bad_tok = tok_app
            .clone()
            .oneshot(
                Request::get("/admin/config")
                    .header("x-admin-token", "short")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bad_tok.status(), StatusCode::UNAUTHORIZED);

        // Untrusted CORS origin rejected on preflight & lacks ACAO header on GET
        let bad_cors = tok_app
            .clone()
            .oneshot(
                Request::options("/admin/config")
                    .header(header::ORIGIN, "https://evil.example")
                    .header(header::HOST, "evil.example")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bad_cors.status(), StatusCode::FORBIDDEN);
        assert!(bad_cors.headers().get(header::ACCESS_CONTROL_ALLOW_ORIGIN).is_none());

        // Loopback origin rejected on 0.0.0.0 non-local bind
        let cross_local_cors = tok_app
            .oneshot(
                Request::options("/admin/config")
                    .header(header::ORIGIN, "http://localhost:3000")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(cross_local_cors.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn session_cap_password_persistence_and_host_ssrf_guards() {
        let state = test_state("127.0.0.1:8190", Some("adm-secret"));
        let app = build_http_router(state.clone());

        // Per-account session cap evicts oldest tokens cleanly
        let mut tokens = Vec::new();
        for _ in 0..(MAX_SESSIONS_PER_ACCOUNT + 2) {
            let r = app
                .clone()
                .oneshot(
                    Request::post("/sessions")
                        .body(Body::from("account_id=cap-test-account-secret"))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(r.status(), StatusCode::OK);
            let bytes = r.into_body().collect().await.unwrap().to_bytes();
            let v: Value = serde_json::from_slice(&bytes).unwrap();
            tokens.push(v["session_token"].as_str().unwrap().to_string());
        }
        assert!(state.get_valid_session(&tokens[0]).await.is_none());
        assert!(state.get_valid_session(&tokens[1]).await.is_none());
        assert!(state.get_valid_session(tokens.last().unwrap()).await.is_some());

        // Setting join_password via /admin/config invalidates password_ok in SQLite too
        let r = app
            .clone()
            .oneshot(
                Request::post("/admin/config")
                    .header("x-admin-token", "adm-secret")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(json!({ "join_password": "new-pw-99" }).to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        let persisted = state.db.load_valid_sessions(0.0).unwrap();
        assert!(persisted.iter().all(|s| !s.password_ok));

        // Host header injection in /entry and /servers.json falls back to public_host
        let r = app
            .clone()
            .oneshot(
                Request::get("/entry")
                    .header("x-durango-join-password", "new-pw-99")
                    .header(header::HOST, "evil.com/steal?x=1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        let entry: Value = serde_json::from_slice(&r.into_body().collect().await.unwrap().to_bytes()).unwrap();
        assert_eq!(entry["frontend_addresses"][0], "127.0.0.1:0");

        // Directory SSRF & query/userinfo injection rejected
        assert!(validate_directory_gateway_url("http://127.0.0.1:8190#frag").is_none());
        for bad_gw in [
            "http://169.254.169.254/latest/meta-data",
            "http://user@127.0.0.1:8190",
            "http://127.0.0.1:8190%3Fx=1",
            "http://127.0.0.1:8190%23frag",
            "http://0.0.0.0:8190",
        ] {
            let r = app
                .clone()
                .oneshot(
                    Request::get(format!("/api/directory/challenge?gateway={bad_gw}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(r.status(), StatusCode::BAD_REQUEST, "should reject {bad_gw}");
        }
    }

    #[tokio::test]
    async fn admin_telemetry_persistence_query_and_snapshot_endpoints() {
        use crate::state::MetricSample;

        let state = test_state("127.0.0.1:8190", Some("adm-secret"));
        let now = ServerState::now_unix_secs();

        // 1. SQLite metrics_samples insert, load, and prune
        let s1 = MetricSample {
            ts: now - 3600.0,
            online: 2,
            sessions: 4,
            resting: 1,
            bans: 0,
            events_1m: 12,
        };
        let s2 = MetricSample {
            ts: now - 1800.0,
            online: 7,
            sessions: 9,
            resting: 2,
            bans: 1,
            events_1m: 34,
        };
        state.db.insert_metric_sample(&s1).unwrap();
        state.db.insert_metric_sample(&s2).unwrap();
        let loaded = state.db.load_metric_samples_since(now - 4000.0).unwrap();
        assert!(loaded.iter().any(|s| (s.ts - s1.ts).abs() < 0.01 && s.online == 2));
        assert!(loaded.iter().any(|s| (s.ts - s2.ts).abs() < 0.01 && s.online == 7));
        let pruned = state.db.prune_metric_samples_before(now - 2000.0).unwrap();
        assert_eq!(pruned, 1);
        let after_prune = state.db.load_metric_samples_since(now - 4000.0).unwrap();
        assert!(!after_prune.iter().any(|s| (s.ts - s1.ts).abs() < 0.01));

        // 2. Two-tier query_metrics merges archive + hi-res and preserves peaks on downsample
        {
            let mut arch = state.metrics_archive.write().await;
            arch.clear();
            for i in 0..60 {
                arch.push_back(MetricSample {
                    ts: now - 3500.0 + (i as f64) * 10.0,
                    online: if i == 25 { 15 } else { 1 },
                    sessions: 2,
                    resting: 0,
                    bans: 0,
                    events_1m: if i == 25 { 99 } else { 3 },
                });
            }
            let mut hist = state.metrics_history.write().await;
            hist.clear();
            for i in 0..40 {
                hist.push_back(MetricSample {
                    ts: now - 200.0 + (i as f64) * 2.0,
                    online: 3,
                    sessions: 5,
                    resting: 1,
                    bans: 0,
                    events_1m: 8,
                });
            }
        }
        let (merged, _step, raw_count) = state.query_metrics(now - 3600.0, now, 20).await;
        assert_eq!(raw_count, 100);
        assert!(merged.len() <= 21);
        assert!(merged.iter().any(|m| m.online == 15 && m.events_1m == 99));
        assert!(merged.iter().any(|m| m.online == 3 && m.sessions == 5));

        let app = build_http_router(state.clone());

        // 3. GET /admin renders Grafana time-picker, interactive legend, and brush zoom
        let html_resp = app
            .clone()
            .oneshot(Request::get("/admin").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(html_resp.status(), StatusCode::OK);
        let html = String::from_utf8(
            html_resp
                .into_body()
                .collect()
                .await
                .unwrap()
                .to_bytes()
                .to_vec(),
        )
        .unwrap();
        assert!(html.contains("id=\"tpPop\""));
        assert!(html.contains("id=\"tsLegendItems\""));
        assert!(html.contains("id=\"tsBrush\""));
        assert!(!html.contains("preserveAspectRatio=\"none\" id=\"tsSvg\""));
        assert!(html.contains("getUTCHours()"));
        assert!(html.contains("fmtDateTime(b.expires_at)"));
        assert!(!html.contains("toLocaleTimeString("));
        assert!(!html.contains("1000).toLocaleString("));
        assert!(!html.contains("getTimezoneOffset("));

        // 4. GET /admin/snapshot with explicit from/to/max_points returns window metadata
        let from = now - 3600.0;
        let to = now - 100.0;
        let snap_resp = app
            .oneshot(
                Request::get(format!(
                    "/admin/snapshot?from={from:.2}&to={to:.2}&max_points=120"
                ))
                .header("x-admin-token", "adm-secret")
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(snap_resp.status(), StatusCode::OK);
        let snap: Value =
            serde_json::from_slice(&snap_resp.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        assert_eq!(snap["ok"], true);
        assert!(snap["window_from"].as_f64().is_some());
        assert!(snap["window_to"].as_f64().is_some());
        assert!(snap["metrics_step_secs"].as_f64().is_some());
        assert!(snap["metrics_raw_count"].as_u64().unwrap() > 0);
        assert!(snap["started_at"].as_f64().is_some());
        assert!(!snap["metrics"].as_array().unwrap().is_empty());
    }

    #[tokio::test]
    async fn admin_statistics_persists_human_bot_splits_islands_and_prometheus_metrics() {
        let state = test_state("127.0.0.1:8190", Some("adm-secret"));
        let now = ServerState::now_unix_secs();

        let mk_char = |eid: &str, owner: &str, name: &str, rid: &str| crate::db::CharacterRecord {
            entity_id: eid.into(),
            owner_key: owner.into(),
            name: name.into(),
            job: 0,
            level: 10,
            region_id: rid.into(),
            terrain_id: "pe10gr_1".into(),
            pos_x: 12000.0,
            pos_y: 12000.0,
            disconnected_at: now,
            created_at: now,
            gender: "male".into(),
            model_info: String::new(),
            exp: 0,
            untrained_count: 0,
            life: 100.0,
            stamina: 100.0,
            energy: 100.0,
            fatigue: 0.0,
        };
        state
            .db
            .upsert_character(&mk_char("h-1", "usr_h1", "HumanOne", "tamed-grassland-lv10-01"))
            .unwrap();
        state
            .db
            .upsert_character(&mk_char("b-1", "usr_b1", "[Bot] GatherOne", "unstable-tropical-lv18-01"))
            .unwrap();
        state.db.set_character_is_bot("b-1", true).unwrap();
        let _ = state.db.credit_t_stone("h-1", 5_000);

        state.db.incr_actor_counter("h-1", "items_gathered", 12, now);
        state.db.incr_actor_counter("b-1", "items_gathered", 30, now);
        state.db.incr_actor_counter("h-1", "items_crafted", 3, now);
        state.db.incr_actor_counter("h-1", "structures_built", 2, now);
        state.db.incr_actor_counter("h-1", "dinos_killed", 4, now);
        state.db.incr_item_activity("reed", "Reed", 12, 0, now);
        state.db.incr_item_activity("stone_knife", "Stone Blade", 0, 3, now);

        state
            .ensure_region_wildlife("tamed-grassland-lv10-01", (64, 64))
            .await;

        let app = build_http_router(state.clone());

        let snap_resp = app
            .clone()
            .oneshot(
                Request::get("/admin/snapshot")
                    .header("x-admin-token", "adm-secret")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(snap_resp.status(), StatusCode::OK);
        let snap: Value =
            serde_json::from_slice(&snap_resp.into_body().collect().await.unwrap().to_bytes())
                .unwrap();

        let st = &snap["statistics"];
        assert_eq!(st["summary"]["characters_human"], 1);
        assert_eq!(st["summary"]["characters_bot"], 1);
        assert_eq!(st["summary"]["items_gathered_human"], 12);
        assert_eq!(st["summary"]["items_gathered_bot"], 30);
        assert_eq!(st["summary"]["items_crafted_human"], 3);
        assert_eq!(st["summary"]["structures_built_human"], 2);
        assert_eq!(st["summary"]["dinos_killed_human"], 4);
        assert!(st["summary"]["dinos_spawned_total"].as_i64().unwrap() > 0);
        assert!(st["summary"]["dinos_live_total"].as_i64().unwrap() > 0);
        assert_eq!(st["economy"]["t_stone_human_total"], 55_000);
        assert_eq!(st["economy"]["t_stone_bot_total"], 50_000);
        assert_eq!(st["top_gathered"][0]["prototype_id"], "reed");
        assert_eq!(st["top_crafted"][0]["prototype_id"], "stone_knife");

        let tamed_island = st["islands"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["region_id"] == "tamed-grassland-lv10-01")
            .expect("tamed-grassland-lv10-01 in island stats");
        assert_eq!(tamed_island["players_human"], 1);
        assert!(tamed_island["dinos_alive"].as_i64().unwrap() > 0);

        let prom_resp = app
            .clone()
            .oneshot(
                Request::get("/metrics")
                    .header("x-admin-token", "adm-secret")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(prom_resp.status(), StatusCode::OK);
        let prom = String::from_utf8(
            prom_resp.into_body().collect().await.unwrap().to_bytes().to_vec(),
        )
        .unwrap();
        assert!(prom.contains("durango_items_gathered_total{kind=\"human\"} 12"));
        assert!(prom.contains("durango_items_gathered_total{kind=\"bot\"} 30"));
        assert!(prom.contains("durango_t_stone_circulating{kind=\"human\"} 55000"));
        assert!(prom.contains("durango_dinos_spawned_total "));

        let admin_resp = app
            .oneshot(Request::get("/admin").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(admin_resp.status(), StatusCode::OK);
        let admin_html = String::from_utf8(
            admin_resp.into_body().collect().await.unwrap().to_bytes().to_vec(),
        )
        .unwrap();
        assert!(admin_html.contains("id=\"v-stats\""));
        assert!(admin_html.contains("id=\"stIslandTbl\""));
    }
}

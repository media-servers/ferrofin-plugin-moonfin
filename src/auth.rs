use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::http_client::{get_json, HttpBackend};
use crate::models::{normalize_http_url, CallerIdentity, PluginConfig, Request, Response};
use crate::store::{KvBackend, Store};

const AUTH_CACHE_TTL_SECS: u64 = 300;

#[derive(Serialize, Deserialize)]
struct CachedUser {
    user_id: String,
    is_admin: bool,
}

#[derive(Deserialize)]
struct UsersMeResponse {
    #[serde(rename = "Id", alias = "id")]
    id: Option<String>,
    #[serde(rename = "Policy", alias = "policy")]
    policy: Option<UsersMePolicy>,
}

#[derive(Deserialize)]
struct UsersMePolicy {
    #[serde(rename = "IsAdministrator", alias = "isAdministrator", default)]
    is_administrator: bool,
}

/// Extracts a Jellyfin/Ferrofin auth token from headers or query parameters.
pub fn extract_token(req: &Request) -> Option<String> {
    if let Some(tok) = req
        .header("X-Emby-Token")
        .or_else(|| req.header("X-MediaBrowser-Token"))
    {
        let t = tok.trim();
        if !t.is_empty() {
            return Some(t.to_owned());
        }
    }

    if let Some(auth) = req.header("Authorization") {
        if let Some(tok) = parse_mediabrowser_auth(auth) {
            return Some(tok);
        }
        if let Some(rest) = strip_prefix_ignore_ascii_case(auth.trim(), "Bearer ") {
            let t = rest.trim();
            if !t.is_empty() {
                return Some(t.to_owned());
            }
        }
    }

    let params = req.query_params();
    for key in ["api_key", "ApiKey"] {
        if let Some(val) = params.get(key) {
            let t = val.trim();
            if !t.is_empty() {
                return Some(t.to_owned());
            }
        }
    }

    None
}

fn parse_mediabrowser_auth(header: &str) -> Option<String> {
    let trimmed = header.trim();
    let rest = strip_prefix_ignore_ascii_case(trimmed, "MediaBrowser ")
        .or_else(|| strip_prefix_ignore_ascii_case(trimmed, "Emby "))?;

    for part in rest.split(',') {
        let part = part.trim();
        if let Some((k, v)) = part.split_once('=') {
            if k.trim().eq_ignore_ascii_case("Token") {
                let val = v.trim().trim_matches('"').trim();
                if !val.is_empty() {
                    return Some(val.to_owned());
                }
            }
        }
    }
    None
}

fn strip_prefix_ignore_ascii_case<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    if s.len() >= prefix.len() && s[..prefix.len()].eq_ignore_ascii_case(prefix) {
        Some(&s[prefix.len()..])
    } else {
        None
    }
}

/// Resolves the caller's `user_id` and `is_admin` status.
///
/// 1. Uses Ferrofin's host-resolved `request.is_authenticated` + `request.user_id` first.
/// 2. Falls back to resolving an extracted token against `/Users/Me` (with KV TTL cache)
///    when `ferrofinLocalUrl` is configured.
pub fn resolve_caller<S: KvBackend, H: HttpBackend>(
    req: &Request,
    cfg: &PluginConfig,
    store: &Store<S>,
    http: &H,
) -> Result<CallerIdentity, Response> {
    if req.is_authenticated {
        if let Some(uid) = req
            .user_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Ok(CallerIdentity {
                user_id: uid.to_owned(),
                is_admin: req.is_admin,
            });
        }
    }

    let Some(token) = extract_token(req) else {
        return Err(Response::error(401, "Authentication required"));
    };

    let Some(base_url) = normalize_http_url(&cfg.ferrofin_local_url) else {
        return Err(Response::error(401, "Authentication required"));
    };

    let token_hash = hex::encode(Sha256::digest(token.as_bytes()));
    let cache_key = format!("auth:tok:{token_hash}");

    if let Some(cached) = store.get_cached::<CachedUser>(&cache_key) {
        return Ok(CallerIdentity {
            user_id: cached.user_id,
            is_admin: cached.is_admin,
        });
    }

    let url = format!("{base_url}/Users/Me");
    let headers = vec![("X-Emby-Token".to_owned(), token)];
    let (status, body) = get_json::<_, UsersMeResponse>(http, &url, &headers)
        .map_err(|_| Response::error(401, "Failed to verify authentication token"))?;

    if status == 401 || status == 403 {
        return Err(Response::error(401, "Invalid or expired token"));
    }

    let Some(me) = body else {
        return Err(Response::error(401, "Authentication verification failed"));
    };
    let Some(user_id) = me.id.filter(|s| !s.trim().is_empty()) else {
        return Err(Response::error(401, "Invalid user profile response"));
    };
    let is_admin = me.policy.map(|p| p.is_administrator).unwrap_or(false);

    let _ = store.set_cached(
        &cache_key,
        &CachedUser {
            user_id: user_id.clone(),
            is_admin,
        },
        AUTH_CACHE_TTL_SECS,
    );

    Ok(CallerIdentity { user_id, is_admin })
}

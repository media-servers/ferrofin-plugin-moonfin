use serde_json::json;

use crate::http_client::HttpBackend;
use crate::models::{percent_decode, CallerIdentity, PluginConfig, Request, Response};

pub fn handle_seerr_config(cfg: &PluginConfig) -> Response {
    let enabled = cfg.seerr_active();
    Response::json(
        200,
        &json!({
            "enabled": enabled,
            "url": cfg.effective_seerr_url(),
            "displayName": if cfg.seerr_display_name.trim().is_empty() {
                "Seerr"
            } else {
                cfg.seerr_display_name.trim()
            },
        }),
    )
}

pub fn handle_seerr_status(cfg: &PluginConfig) -> Response {
    let enabled = cfg.seerr_active();
    let has_key = if cfg.is_holyarrs() {
        !cfg.holyarrs_radarr_key.trim().is_empty() || !cfg.holyarrs_sonarr_key.trim().is_empty()
    } else {
        !cfg.seerr_api_key.trim().is_empty()
    };
    Response::json(
        200,
        &json!({
            "enabled": enabled,
            "authenticated": enabled && has_key,
            "url": cfg.effective_seerr_url(),
            "permissions": 0,
        }),
    )
}

pub fn handle_seerr_validate<H: HttpBackend>(cfg: &PluginConfig, http: &H) -> Response {
    if cfg.is_holyarrs() {
        return crate::routes::holyarrs::handle_holyarrs_validate(cfg, http);
    }
    let Some(base_url) = cfg.normalized_seerr_url() else {
        return Response::json(200, &json!({ "valid": false }));
    };
    if !cfg.enable_seerr || cfg.seerr_api_key.trim().is_empty() {
        return Response::json(200, &json!({ "valid": false }));
    }

    let url = format!("{base_url}/api/v1/status");
    let headers = vec![
        ("X-Api-Key".to_owned(), cfg.seerr_api_key.trim().to_owned()),
        ("Accept".to_owned(), "application/json".to_owned()),
    ];
    let valid = http
        .fetch("GET", &url, &headers, None)
        .map(|r| (200..300).contains(&r.status))
        .unwrap_or(false);

    Response::json(200, &json!({ "valid": valid }))
}

pub fn handle_seerr_proxy<H: HttpBackend>(
    req: &Request,
    subpath: &str,
    caller: &CallerIdentity,
    cfg: &PluginConfig,
    http: &H,
) -> Response {
    if !cfg.seerr_active() {
        return Response::error(503, "Seerr integration is not enabled");
    }
    if !is_valid_seerr_path(subpath) {
        return Response::error(400, "Invalid Seerr API path");
    }
    if cfg.is_holyarrs() {
        return crate::routes::holyarrs::handle_holyarrs_seerr(req, subpath, caller, cfg, http);
    }
    let Some(base_url) = cfg.normalized_seerr_url() else {
        return Response::error(503, "Seerr URL is not configured");
    };
    let api_key = cfg.seerr_api_key.trim();
    if api_key.is_empty() {
        return Response::error(503, "Seerr API key is not configured");
    }

    let method = req.method.to_ascii_uppercase();
    if !matches!(
        method.as_str(),
        "GET" | "POST" | "PUT" | "DELETE" | "PATCH" | "HEAD"
    ) {
        return Response::error(405, "Method not allowed");
    }

    let clean_path = subpath.trim_start_matches('/');
    let mut target_url = if clean_path.starts_with("api/v1/") {
        format!("{base_url}/{clean_path}")
    } else {
        format!("{base_url}/api/v1/{clean_path}")
    };
    if !req.query.is_empty() {
        target_url.push('?');
        target_url.push_str(req.query.trim_start_matches('?'));
    }

    let mut headers = vec![
        ("X-Api-Key".to_owned(), api_key.to_owned()),
        ("X-Moonfin-User-Id".to_owned(), caller.user_id.clone()),
        ("Accept".to_owned(), "application/json".to_owned()),
    ];
    if let Some(ct) = req.header("content-type") {
        headers.push(("Content-Type".to_owned(), ct.to_owned()));
    } else if req.body.as_ref().is_some_and(|b| !b.is_empty()) {
        headers.push(("Content-Type".to_owned(), "application/json".to_owned()));
    }

    let reply = match http.fetch(&method, &target_url, &headers, req.body.as_deref()) {
        Ok(r) => r,
        Err(e) => return Response::error(502, format!("Failed to reach Seerr: {e}")),
    };

    let content_type = reply
        .header("content-type")
        .unwrap_or("application/json")
        .to_owned();

    // Strip any sensitive headers from upstream before returning to client.
    let mut out_headers = vec![("content-type".to_owned(), content_type)];
    for (k, v) in reply.headers {
        let lower = k.to_ascii_lowercase();
        if !matches!(
            lower.as_str(),
            "content-type"
                | "set-cookie"
                | "x-api-key"
                | "authorization"
                | "transfer-encoding"
                | "content-length"
        ) {
            out_headers.push((k, v));
        }
    }

    Response {
        status: reply.status,
        headers: out_headers,
        body: reply.body,
    }
}

pub fn is_valid_seerr_path(path: &str) -> bool {
    let decoded = percent_decode(path);
    if decoded.is_empty() || decoded.contains('\\') || decoded.contains('\0') {
        return false;
    }
    for seg in decoded.split('/') {
        if seg == "." || seg == ".." {
            return false;
        }
    }
    true
}

use serde_json::json;

use crate::models::{CallerIdentity, PingResponse, PluginConfig, Request, Response};

pub fn handle_ping(req: &Request, cfg: &PluginConfig) -> Response {
    let profile = req
        .query_param("profile")
        .map(|p| p.to_ascii_lowercase())
        .filter(|p| matches!(p.as_str(), "desktop" | "mobile" | "tv"))
        .unwrap_or_else(|| "global".to_owned());

    let payload = PingResponse {
        installed: true,
        version: env!("CARGO_PKG_VERSION").to_owned(),
        settings_sync_enabled: cfg.enable_settings_sync,
        server_name: "Ferrofin".to_owned(),
        seerr_enabled: cfg.seerr_active(),
        seerr_url: if cfg.seerr_active() {
            cfg.normalized_seerr_url()
        } else {
            None
        },
        mdblist_available: cfg.mdblist_active(),
        tmdb_available: cfg.tmdb_active(),
        tmdb_thumbs_supported: cfg.tmdb_active(),
        tmdb_person_links_supported: cfg.tmdb_active(),
        tmdb_reviews_supported: cfg.tmdb_active(),
        tmdb_details_supported: cfg.tmdb_active(),
        discover_charts_supported: cfg.tmdb_active() || cfg.mdblist_active(),
        messages_supported: cfg.enable_server_messages,
        recommendations_supported: false,
        pin_supported: cfg.enable_pin_protection,
        client_log_supported: false,
        smart_search_enabled: false,
        calendar_available: false,
        arr_queue_available: false,
        push_supported: false,
        default_settings: cfg.defaults_for_profile(&profile),
    };

    Response::json(200, &payload)
}

pub fn handle_whoami(caller: &CallerIdentity) -> Response {
    Response::json(
        200,
        &json!({
            "userId": caller.user_id,
            "admin": caller.is_admin,
            "userName": caller.user_id,
            "profileId": "",
            "profileName": "",
        }),
    )
}


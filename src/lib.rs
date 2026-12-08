pub mod auth;
pub mod config_page;
pub mod http_client;
pub mod models;
pub mod routes;
pub mod store;

use auth::resolve_caller;
use http_client::HttpBackend;
use models::{PluginConfig, Request, Response};
use store::{KvBackend, Store};

/// Normalizes an incoming request path so both `/Moonfin/...` and `/...`
/// (under `/Plugins/{id}/web/...`) route identically.
pub fn normalize_route_path(raw_path: &str) -> String {
    let trimmed = raw_path.trim_end_matches('/');
    let path = if trimmed.is_empty() { "/" } else { trimmed };
    let lower = path.to_ascii_lowercase();
    if lower == "/moonfin" {
        "/".to_owned()
    } else if lower.starts_with("/moonfin/") {
        let offset = "/moonfin".len();
        format!("/{}", &path[offset + 1..])
    } else {
        path.to_owned()
    }
}

/// Pure-Rust HTTP router decoupled from WIT bindings for easy unit testing.
pub fn route_request<S: KvBackend, H: HttpBackend>(
    req: &Request,
    cfg: &PluginConfig,
    store: &Store<S>,
    http: &H,
) -> Response {
    let method = req.method.to_ascii_uppercase();
    let norm = normalize_route_path(&req.path);
    let lower = norm.to_ascii_lowercase();

    // Every Moonfin route requires an authenticated user.
    let caller = match resolve_caller(req, cfg, store, http) {
        Ok(c) => c,
        Err(resp) => return resp,
    };

    match (method.as_str(), lower.as_str()) {
        // Status & discovery
        ("GET", "/ping") => routes::status::handle_ping(req, cfg),
        ("GET", "/whoami") => routes::status::handle_whoami(&caller),

        // Multi-profile settings sync
        ("GET", "/settings") => routes::settings::handle_get_settings(&caller, cfg, store),
        ("POST", "/settings") => routes::settings::handle_post_settings(req, &caller, cfg, store),
        ("DELETE", "/settings") => routes::settings::handle_delete_settings(&caller, cfg, store),
        ("GET", "/settings/stream") => routes::settings::handle_stream(cfg),
        ("GET", "/defaults") => routes::settings::handle_defaults(req, cfg),

        ("GET", "/settings/detailsscreenblur") => {
            routes::settings::handle_get_blur(None, &caller, cfg, store)
        }
        ("POST", "/settings/detailsscreenblur") => {
            routes::settings::handle_post_blur(req, None, &caller, cfg, store)
        }
        ("GET", "/settings/detailsscreenopacity") => {
            routes::settings::handle_get_opacity(None, &caller, cfg, store)
        }
        ("POST", "/settings/detailsscreenopacity") => {
            routes::settings::handle_post_opacity(req, None, &caller, cfg, store)
        }

        // Per-user PIN protection
        ("GET", "/pin") => routes::pin::handle_pin_status(&caller, cfg, store),
        ("PUT", "/pin") => routes::pin::handle_set_pin(req, &caller, cfg, store),
        ("DELETE", "/pin") => routes::pin::handle_remove_pin(req, &caller, cfg, store),
        ("POST", "/pin/verify") => routes::pin::handle_verify_pin(req, &caller, cfg, store),

        // Seerr config & status
        ("GET", "/seerr/config") | ("GET", "/jellyseerr/config") => {
            routes::seerr::handle_seerr_config(cfg)
        }
        ("GET", "/seerr/status") => routes::seerr::handle_seerr_status(cfg),
        ("GET", "/seerr/validate") => routes::seerr::handle_seerr_validate(cfg, http),

        // MDBList & TMDB metadata & discovery
        ("GET", "/mdblist/ratings") => {
            routes::metadata::handle_mdblist_ratings(req, &caller, cfg, store, http)
        }
        ("GET", "/mdblist/watchingnow") => {
            routes::metadata::handle_mdblist_watching_now(req, &caller, cfg, store, http)
        }
        ("GET", "/tmdb/details") => {
            routes::metadata::handle_tmdb_details(req, &caller, cfg, store, http)
        }
        ("GET", "/tmdb/productioncompanies") => {
            routes::metadata::handle_tmdb_companies(req, &caller, cfg, store, http)
        }
        ("GET", "/tmdb/studiologos") => routes::metadata::handle_tmdb_studio_logos(),
        ("GET", "/tmdb/episoderating") => {
            routes::metadata::handle_tmdb_episode(req, &caller, cfg, store, http)
        }
        ("GET", "/tmdb/seasonratings") => {
            routes::metadata::handle_tmdb_season(req, &caller, cfg, store, http)
        }
        ("GET", "/tmdb/nextepisode") => {
            routes::metadata::handle_tmdb_next_episode(req, &caller, cfg, store, http)
        }
        ("GET", "/tmdb/personlinks") => {
            routes::metadata::handle_tmdb_person_links(req, &caller, cfg, store, http)
        }
        ("GET", "/tmdb/reviews") => {
            routes::metadata::handle_tmdb_reviews(req, &caller, cfg, store, http)
        }
        ("GET", "/tmdb/thumb") => {
            routes::metadata::handle_tmdb_thumb(req, &caller, cfg, store, http)
        }
        ("GET", "/customrows/items") => {
            routes::metadata::handle_custom_rows(req, &caller, cfg, store, http)
        }

        // Server broadcast / messages
        ("GET", "/messages") => routes::messages::handle_get_messages(&caller, cfg, store),
        ("GET", "/admin/messages") => routes::messages::handle_admin_get_messages(&caller, store),
        ("POST", "/admin/messages") | ("POST", "/broadcast") => {
            routes::messages::handle_admin_post_message(req, &caller, store)
        }

        _ => route_dynamic(req, &method, &norm, &lower, &caller, cfg, store, http),
    }
}

#[allow(clippy::too_many_arguments)]
fn route_dynamic<S: KvBackend, H: HttpBackend>(
    req: &Request,
    method: &str,
    norm: &str,
    lower: &str,
    caller: &models::CallerIdentity,
    cfg: &PluginConfig,
    store: &Store<S>,
    http: &H,
) -> Response {
    if let Some(profile) = strip_prefix_ci(norm, "/settings/profile/") {
        return match method {
            "POST" => routes::settings::handle_post_profile(req, profile, caller, cfg, store),
            "DELETE" => routes::settings::handle_delete_profile(profile, caller, cfg, store),
            _ => Response::error(405, "Method not allowed"),
        };
    }

    if let Some(profile) = strip_prefix_ci(norm, "/settings/resolved/") {
        if method == "GET" {
            return routes::settings::handle_resolved(profile, caller, cfg, store);
        }
        return Response::error(405, "Method not allowed");
    }

    if let Some(profile) = strip_prefix_ci(norm, "/settings/detailsscreenblur/") {
        return match method {
            "GET" => routes::settings::handle_get_blur(Some(profile), caller, cfg, store),
            "POST" => routes::settings::handle_post_blur(req, Some(profile), caller, cfg, store),
            _ => Response::error(405, "Method not allowed"),
        };
    }

    if let Some(profile) = strip_prefix_ci(norm, "/settings/detailsscreenopacity/") {
        return match method {
            "GET" => routes::settings::handle_get_opacity(Some(profile), caller, cfg, store),
            "POST" => routes::settings::handle_post_opacity(req, Some(profile), caller, cfg, store),
            _ => Response::error(405, "Method not allowed"),
        };
    }

    if let Some(rest) = strip_prefix_ci(norm, "/users/") {
        if let Some(user_id) = strip_suffix_ci(rest, "/pin") {
            return match method {
                "PUT" => routes::pin::handle_admin_set_pin(req, user_id, caller, cfg, store),
                "DELETE" => routes::pin::handle_admin_remove_pin(user_id, caller, cfg, store),
                _ => Response::error(405, "Method not allowed"),
            };
        }
    }

    if let Some(company_id) = strip_prefix_ci(norm, "/tmdb/studioimage/") {
        if method == "GET" {
            return routes::metadata::handle_tmdb_studio_image(
                company_id, caller, cfg, store, http,
            );
        }
        return Response::error(405, "Method not allowed");
    }

    if let Some(msg_id) = strip_prefix_ci(norm, "/admin/messages/") {
        if method == "DELETE" {
            return routes::messages::handle_admin_delete_message(msg_id, caller, store);
        }
        return Response::error(405, "Method not allowed");
    }

    // Seerr proxy: /Moonfin/Seerr/Api/{*path}, /Moonfin/Seerr/{*path}, or direct /api/v1/{*path}
    if let Some(subpath) = strip_prefix_ci(norm, "/seerr/api/") {
        return routes::seerr::handle_seerr_proxy(req, subpath, caller, cfg, http);
    }
    if let Some(subpath) = strip_prefix_ci(norm, "/api/v1/") {
        return routes::seerr::handle_seerr_proxy(req, subpath, caller, cfg, http);
    }
    if let Some(subpath) = strip_prefix_ci(norm, "/seerr/") {
        if !matches!(lower, "/seerr/config" | "/seerr/status" | "/seerr/validate") {
            return routes::seerr::handle_seerr_proxy(req, subpath, caller, cfg, http);
        }
    }

    Response::error(404, format!("Route not found: {method} {norm}"))
}

fn strip_prefix_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    if s.len() >= prefix.len() && s[..prefix.len()].eq_ignore_ascii_case(prefix) {
        Some(&s[prefix.len()..])
    } else {
        None
    }
}

fn strip_suffix_ci<'a>(s: &'a str, suffix: &str) -> Option<&'a str> {
    if s.len() >= suffix.len() && s[s.len() - suffix.len()..].eq_ignore_ascii_case(suffix) {
        Some(&s[..s.len() - suffix.len()])
    } else {
        None
    }
}

// ── WIT Component Model Bindings (wasm32-wasip2) ─────────────────────────────
#[cfg(target_arch = "wasm32")]
mod wasm_plugin {
    #[allow(clippy::too_many_arguments)]
    mod bindings {
        wit_bindgen::generate!({
            path: "wit",
            world: "plugin",
        });
    }

    pub(crate) use bindings::ferrofin;
    use bindings::*;
    use ferrofin::plugin::host;
    use ferrofin::plugin::types::LogLevel;

    use crate::config_page::render_config_page;
    use crate::http_client::HostHttpBackend;
    use crate::models::{PluginConfig, Request};
    use crate::route_request;
    use crate::store::{HostKvBackend, Store};

    struct MoonfinPlugin;

    impl Guest for MoonfinPlugin {
        fn descriptor() -> PluginDescriptor {
            PluginDescriptor {
                id: env!("FERROFIN_PLUGIN_GUID").to_owned(),
                name: env!("FERROFIN_PLUGIN_NAME").to_owned(),
                version: env!("CARGO_PKG_VERSION").to_owned(),
                description: env!("FERROFIN_PLUGIN_DESCRIPTION").to_owned(),
            }
        }

        fn default_config() -> String {
            serde_json::to_string_pretty(&PluginConfig::default())
                .unwrap_or_else(|_| "{}".to_owned())
        }

        fn config_pages() -> Vec<ConfigPage> {
            let html =
                render_config_page(env!("FERROFIN_PLUGIN_GUID"), env!("FERROFIN_PLUGIN_NAME"));
            vec![ConfigPage {
                name: "moonfin-config".to_owned(),
                content: html.into_bytes(),
                enable_in_main_menu: false,
            }]
        }

        fn declared_egress() -> Vec<String> {
            env!("FERROFIN_PLUGIN_EGRESS")
                .split(',')
                .filter(|e| !e.is_empty())
                .map(str::to_owned)
                .collect()
        }

        fn provider_info() -> Option<ProviderDescriptor> {
            None
        }

        fn scan_targets() -> Vec<String> {
            Vec::new()
        }

        fn scan_media(_item: ItemSummary) -> Result<(), String> {
            Ok(())
        }

        fn web_transforms() -> Vec<WebTransform> {
            Vec::new()
        }

        fn handle_request(request: PluginRequest) -> PluginResponse {
            let cfg = PluginConfig::from_json_str(&host::get_config());
            let kv = HostKvBackend;
            let store = Store::new(&kv);
            let http = HostHttpBackend;

            let req = Request {
                method: request.method,
                path: request.path,
                query: request.query,
                headers: request.headers,
                body: request.body,
                user_id: request.user_id,
                is_admin: request.is_admin,
                is_authenticated: request.is_authenticated,
            };

            let resp = route_request(&req, &cfg, &store, &http);
            PluginResponse {
                status: resp.status,
                headers: resp.headers,
                body: resp.body,
            }
        }

        fn tasks() -> Vec<TaskDescriptor> {
            Vec::new()
        }

        fn run_task(task_id: String) -> Result<(), String> {
            host::log(LogLevel::Warn, &format!("unknown task `{task_id}`"));
            Err(format!("unknown task `{task_id}`"))
        }

        fn on_event(_event_name: String, _event_json: String) {}

        fn remote_images(_item: ItemSummary) -> Result<Vec<ImageCandidate>, String> {
            Ok(Vec::new())
        }

        fn metadata_lookup(
            _item: ItemSummary,
            _provider_ids: Vec<(String, String)>,
        ) -> Result<Option<MetadataResult>, String> {
            Ok(None)
        }
    }

    bindings::export!(MoonfinPlugin with_types_in bindings);
}

#[cfg(target_arch = "wasm32")]
pub(crate) use wasm_plugin::ferrofin;

#[cfg(test)]
mod tests;

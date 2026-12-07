use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::models::{CallerIdentity, PluginConfig, Request, Response};
use crate::store::{KvBackend, Store};

pub const VALID_PROFILES: [&str; 4] = ["global", "desktop", "mobile", "tv"];

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct SettingsMeta {
    schema_version: u32,
    sync_enabled: bool,
    last_updated: u64,
    last_updated_by: String,
    #[serde(default)]
    extra: Map<String, Value>,
}

pub fn normalize_profile(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "global" => Some("global"),
        "desktop" => Some("desktop"),
        "mobile" => Some("mobile"),
        "tv" => Some("tv"),
        _ => None,
    }
}

fn profile_key(user_id: &str, profile: &str) -> String {
    format!("user:{user_id}:settings:{profile}")
}

fn meta_key(user_id: &str) -> String {
    format!("user:{user_id}:settings:meta")
}

fn check_sync_enabled(cfg: &PluginConfig) -> Option<Response> {
    if !cfg.enable_settings_sync {
        Some(Response::error(503, "Settings sync is disabled"))
    } else {
        None
    }
}

pub fn handle_get_settings<S: KvBackend>(
    caller: &CallerIdentity,
    cfg: &PluginConfig,
    store: &Store<S>,
) -> Response {
    if let Some(resp) = check_sync_enabled(cfg) {
        return resp;
    }

    let meta: Option<SettingsMeta> = match store.get_json(&meta_key(&caller.user_id)) {
        Ok(m) => m,
        Err(e) => return Response::error(500, format!("Failed to read settings: {e}")),
    };

    let Some(meta) = meta else {
        return Response::error(404, "No settings found for user");
    };

    let mut env = Map::new();
    for (k, v) in meta.extra {
        env.insert(k, v);
    }
    env.insert("schemaVersion".to_owned(), json!(meta.schema_version));
    env.insert("syncEnabled".to_owned(), json!(meta.sync_enabled));
    env.insert("lastUpdated".to_owned(), json!(meta.last_updated));
    env.insert("lastUpdatedBy".to_owned(), json!(meta.last_updated_by));

    for profile in VALID_PROFILES {
        if let Ok(Some(map)) =
            store.get_json::<Map<String, Value>>(&profile_key(&caller.user_id, profile))
        {
            env.insert(profile.to_owned(), Value::Object(map));
        }
    }

    Response::json(200, &Value::Object(env))
}

pub fn handle_post_settings<S: KvBackend>(
    req: &Request,
    caller: &CallerIdentity,
    cfg: &PluginConfig,
    store: &Store<S>,
) -> Response {
    if let Some(resp) = check_sync_enabled(cfg) {
        return resp;
    }

    let body = match parse_case_insensitive_body(req) {
        Ok(b) => b,
        Err(resp) => return resp,
    };

    let Some(Value::Object(incoming)) = body.get("settings").cloned() else {
        return Response::error(400, "Settings are required");
    };

    let merge_mode = body
        .get("mergemode")
        .and_then(Value::as_str)
        .unwrap_or("merge");
    let client_id = body
        .get("clientid")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("unknown")
        .to_owned();

    let existing_meta: Option<SettingsMeta> = match store.get_json(&meta_key(&caller.user_id)) {
        Ok(m) => m,
        Err(e) => return Response::error(500, format!("Failed to read settings: {e}")),
    };
    let created = existing_meta.is_none();
    let mut meta = existing_meta.unwrap_or(SettingsMeta {
        schema_version: 2,
        sync_enabled: true,
        last_updated: 0,
        last_updated_by: client_id.clone(),
        extra: Map::new(),
    });

    if let Some(sync_enabled) = incoming.get("syncEnabled").and_then(Value::as_bool) {
        meta.sync_enabled = sync_enabled;
    } else if !meta.sync_enabled && created {
        meta.sync_enabled = true;
    }

    for profile in VALID_PROFILES {
        if let Some(Value::Object(inc_profile)) = incoming.get(profile) {
            let cleaned = clean_profile(inc_profile, cfg);
            let key = profile_key(&caller.user_id, profile);
            if merge_mode.eq_ignore_ascii_case("merge") {
                let mut existing: Map<String, Value> =
                    store.get_json(&key).ok().flatten().unwrap_or_default();
                merge_profile(&mut existing, cleaned);
                if let Err(e) = store.set_json(&key, &existing) {
                    return Response::error(500, format!("Failed to save profile: {e}"));
                }
            } else if let Err(e) = store.set_json(&key, &cleaned) {
                return Response::error(500, format!("Failed to save profile: {e}"));
            }
        } else if !merge_mode.eq_ignore_ascii_case("merge") {
            let _ = store.delete(&profile_key(&caller.user_id, profile));
        }
    }

    for (k, v) in &incoming {
        if !VALID_PROFILES.contains(&k.as_str())
            && !matches!(
                k.as_str(),
                "schemaVersion"
                    | "syncEnabled"
                    | "lastUpdated"
                    | "lastUpdatedBy"
                    | "hiddenContentBaselines"
            )
            && !v.is_null()
        {
            meta.extra.insert(k.clone(), v.clone());
        }
    }

    meta.schema_version = 2;
    meta.last_updated = store.now_secs().saturating_mul(1000);
    meta.last_updated_by = client_id;

    if let Err(e) = store.set_json(&meta_key(&caller.user_id), &meta) {
        return Response::error(500, format!("Failed to save settings metadata: {e}"));
    }

    Response::json(
        200,
        &json!({
            "Success": true,
            "Created": created,
            "UserId": caller.user_id,
        }),
    )
}

pub fn handle_delete_settings<S: KvBackend>(
    caller: &CallerIdentity,
    cfg: &PluginConfig,
    store: &Store<S>,
) -> Response {
    if let Some(resp) = check_sync_enabled(cfg) {
        return resp;
    }

    for profile in VALID_PROFILES {
        if let Err(e) = store.delete(&profile_key(&caller.user_id, profile)) {
            return Response::error(500, format!("Failed to delete profile: {e}"));
        }
    }
    if let Err(e) = store.delete(&meta_key(&caller.user_id)) {
        return Response::error(500, format!("Failed to delete settings: {e}"));
    }

    Response::json(
        200,
        &json!({
            "Success": true,
            "Message": "Settings deleted",
        }),
    )
}

pub fn handle_post_profile<S: KvBackend>(
    req: &Request,
    raw_profile: &str,
    caller: &CallerIdentity,
    cfg: &PluginConfig,
    store: &Store<S>,
) -> Response {
    if let Some(resp) = check_sync_enabled(cfg) {
        return resp;
    }
    let Some(profile) = normalize_profile(raw_profile) else {
        return Response::error(400, format!("Invalid profile: {raw_profile}"));
    };

    let body = match parse_case_insensitive_body(req) {
        Ok(b) => b,
        Err(resp) => return resp,
    };
    let Some(Value::Object(inc_profile)) = body.get("profile").cloned() else {
        return Response::error(400, "Profile settings are required");
    };
    let client_id = body
        .get("clientid")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("unknown")
        .to_owned();

    save_profile_map(caller, cfg, store, profile, &inc_profile, &client_id, None)
}

pub fn handle_delete_profile<S: KvBackend>(
    raw_profile: &str,
    caller: &CallerIdentity,
    cfg: &PluginConfig,
    store: &Store<S>,
) -> Response {
    if let Some(resp) = check_sync_enabled(cfg) {
        return resp;
    }
    let Some(profile) = normalize_profile(raw_profile) else {
        return Response::error(400, format!("Invalid profile: {raw_profile}"));
    };
    if profile == "global" {
        return Response::error(
            400,
            "Can't delete the global profile. Use DELETE /Settings to remove all settings.",
        );
    }

    if let Err(e) = store.delete(&profile_key(&caller.user_id, profile)) {
        return Response::error(500, format!("Failed to delete profile: {e}"));
    }

    if let Ok(Some(mut meta)) = store.get_json::<SettingsMeta>(&meta_key(&caller.user_id)) {
        meta.last_updated = store.now_secs().saturating_mul(1000);
        let _ = store.set_json(&meta_key(&caller.user_id), &meta);
    }

    Response::json(
        200,
        &json!({
            "Success": true,
            "Message": format!("Profile '{raw_profile}' deleted"),
        }),
    )
}

pub fn handle_resolved<S: KvBackend>(
    raw_profile: &str,
    caller: &CallerIdentity,
    cfg: &PluginConfig,
    store: &Store<S>,
) -> Response {
    if let Some(resp) = check_sync_enabled(cfg) {
        return resp;
    }
    let Some(profile) = normalize_profile(raw_profile) else {
        return Response::error(
            400,
            format!("Invalid profile: {raw_profile}. Valid profiles: global, desktop, mobile, tv"),
        );
    };

    let resolved = resolve_profile_map(&caller.user_id, profile, cfg, store);
    Response::json(200, &Value::Object(resolved))
}

pub fn handle_defaults(req: &Request, cfg: &PluginConfig) -> Response {
    let profile = req
        .query_param("profile")
        .as_deref()
        .and_then(normalize_profile)
        .unwrap_or("global");
    Response::json(200, &Value::Object(cfg.defaults_for_profile(profile)))
}

/// Moonfin-Core backs off cleanly to 30s polling when `/Moonfin/Settings/Stream`
/// returns `501 Not Implemented` with `{ "supported": false, "transport": "none" }`.
pub fn handle_stream(cfg: &PluginConfig) -> Response {
    if let Some(resp) = check_sync_enabled(cfg) {
        return resp;
    }
    Response::json(
        501,
        &json!({
            "supported": false,
            "transport": "none",
        }),
    )
}

pub fn handle_get_blur<S: KvBackend>(
    raw_profile: Option<&str>,
    caller: &CallerIdentity,
    cfg: &PluginConfig,
    store: &Store<S>,
) -> Response {
    if let Some(resp) = check_sync_enabled(cfg) {
        return resp;
    }
    let profile = match raw_profile {
        Some(p) => match normalize_profile(p) {
            Some(norm) => norm,
            None => return Response::error(400, format!("Invalid profile: {p}")),
        },
        None => "global",
    };
    let resolved = resolve_profile_map(&caller.user_id, profile, cfg, store);
    let blur = extract_i64(
        resolved
            .get("detailsScreenBlur")
            .or_else(|| resolved.get("detailsBackdropBlur")),
    )
    .unwrap_or(0)
    .clamp(0, 40);

    Response::json(
        200,
        &json!({
            "Profile": profile,
            "DetailsScreenBlur": blur.to_string(),
        }),
    )
}

pub fn handle_post_blur<S: KvBackend>(
    req: &Request,
    raw_profile: Option<&str>,
    caller: &CallerIdentity,
    cfg: &PluginConfig,
    store: &Store<S>,
) -> Response {
    if let Some(resp) = check_sync_enabled(cfg) {
        return resp;
    }
    let body = match parse_case_insensitive_body(req) {
        Ok(b) => b,
        Err(resp) => return resp,
    };
    let Some(n) = extract_i64(body.get("detailsscreenblur")) else {
        return Response::error(400, "detailsScreenBlur must be a numeric value");
    };
    let profile_str = raw_profile
        .or_else(|| body.get("profile").and_then(Value::as_str))
        .unwrap_or("global");
    let Some(profile) = normalize_profile(profile_str) else {
        return Response::error(400, format!("Invalid profile: {profile_str}"));
    };
    let clamped = n.clamp(0, 40);
    let client_id = body
        .get("clientid")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("moonfin-detailsScreenBlur-endpoint");

    let mut patch = Map::new();
    patch.insert("detailsBackdropBlur".to_owned(), json!(clamped));
    patch.insert("detailsScreenBlur".to_owned(), json!(clamped.to_string()));

    let mut extra = Map::new();
    extra.insert("Profile".to_owned(), json!(profile));
    extra.insert("DetailsScreenBlur".to_owned(), json!(clamped.to_string()));

    save_profile_map(caller, cfg, store, profile, &patch, client_id, Some(extra))
}

pub fn handle_get_opacity<S: KvBackend>(
    raw_profile: Option<&str>,
    caller: &CallerIdentity,
    cfg: &PluginConfig,
    store: &Store<S>,
) -> Response {
    if let Some(resp) = check_sync_enabled(cfg) {
        return resp;
    }
    let profile = match raw_profile {
        Some(p) => match normalize_profile(p) {
            Some(norm) => norm,
            None => return Response::error(400, format!("Invalid profile: {p}")),
        },
        None => "global",
    };
    let resolved = resolve_profile_map(&caller.user_id, profile, cfg, store);
    let opacity = extract_i64(resolved.get("detailsBackdropOpacity"))
        .unwrap_or(90)
        .clamp(0, 100);

    Response::json(
        200,
        &json!({
            "Profile": profile,
            "DetailsScreenOpacity": opacity,
        }),
    )
}

pub fn handle_post_opacity<S: KvBackend>(
    req: &Request,
    raw_profile: Option<&str>,
    caller: &CallerIdentity,
    cfg: &PluginConfig,
    store: &Store<S>,
) -> Response {
    if let Some(resp) = check_sync_enabled(cfg) {
        return resp;
    }
    let body = match parse_case_insensitive_body(req) {
        Ok(b) => b,
        Err(resp) => return resp,
    };
    let Some(n) = extract_i64(body.get("detailsscreenopacity")) else {
        return Response::error(400, "detailsScreenOpacity is required");
    };
    let profile_str = raw_profile
        .or_else(|| body.get("profile").and_then(Value::as_str))
        .unwrap_or("global");
    let Some(profile) = normalize_profile(profile_str) else {
        return Response::error(400, format!("Invalid profile: {profile_str}"));
    };
    let clamped = n.clamp(0, 100);
    let client_id = body
        .get("clientid")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("moonfin-detailsScreenOpacity-endpoint");

    let mut patch = Map::new();
    patch.insert("detailsBackdropOpacity".to_owned(), json!(clamped));

    let mut extra = Map::new();
    extra.insert("Profile".to_owned(), json!(profile));
    extra.insert("DetailsScreenOpacity".to_owned(), json!(clamped));

    save_profile_map(caller, cfg, store, profile, &patch, client_id, Some(extra))
}

fn save_profile_map<S: KvBackend>(
    caller: &CallerIdentity,
    cfg: &PluginConfig,
    store: &Store<S>,
    profile: &str,
    incoming: &Map<String, Value>,
    client_id: &str,
    extra: Option<Map<String, Value>>,
) -> Response {
    let cleaned = clean_profile(incoming, cfg);
    let key = profile_key(&caller.user_id, profile);

    let existing_meta: Option<SettingsMeta> = match store.get_json(&meta_key(&caller.user_id)) {
        Ok(m) => m,
        Err(e) => return Response::error(500, format!("Failed to read settings: {e}")),
    };
    let created = existing_meta.is_none();

    let mut existing: Map<String, Value> = store.get_json(&key).ok().flatten().unwrap_or_default();
    merge_profile(&mut existing, cleaned);
    if let Err(e) = store.set_json(&key, &existing) {
        return Response::error(500, format!("Failed to save profile: {e}"));
    }

    let mut meta = existing_meta.unwrap_or(SettingsMeta {
        schema_version: 2,
        sync_enabled: true,
        last_updated: 0,
        last_updated_by: client_id.to_owned(),
        extra: Map::new(),
    });
    meta.schema_version = 2;
    meta.last_updated = store.now_secs().saturating_mul(1000);
    meta.last_updated_by = client_id.to_owned();
    if let Err(e) = store.set_json(&meta_key(&caller.user_id), &meta) {
        return Response::error(500, format!("Failed to save settings metadata: {e}"));
    }

    let mut out = Map::new();
    out.insert("Success".to_owned(), json!(true));
    out.insert("Created".to_owned(), json!(created));
    out.insert("UserId".to_owned(), json!(caller.user_id));
    if let Some(ex) = extra {
        for (k, v) in ex {
            out.insert(k, v);
        }
    }
    Response::json(200, &Value::Object(out))
}

pub fn resolve_profile_map<S: KvBackend>(
    user_id: &str,
    profile: &str,
    cfg: &PluginConfig,
    store: &Store<S>,
) -> Map<String, Value> {
    let defaults = cfg.defaults_for_profile(profile);
    let global: Map<String, Value> = store
        .get_json(&profile_key(user_id, "global"))
        .ok()
        .flatten()
        .unwrap_or_default();
    let device: Map<String, Value> = if profile != "global" {
        store
            .get_json(&profile_key(user_id, profile))
            .ok()
            .flatten()
            .unwrap_or_default()
    } else {
        Map::new()
    };

    let layers = [&device, &global, &defaults];
    let mut out = Map::new();
    for layer in layers.iter().rev() {
        for (k, v) in *layer {
            if v.is_null() || k == "homeSections" || k == "homeRowOrder" {
                continue;
            }
            out.insert(k.clone(), v.clone());
        }
    }

    for layer in &layers {
        let sections = layer.get("homeSections").filter(|v| !v.is_null());
        let order = layer.get("homeRowOrder").filter(|v| !v.is_null());
        if sections.is_some() || order.is_some() {
            if let Some(s) = sections {
                out.insert("homeSections".to_owned(), s.clone());
            }
            if let Some(o) = order {
                out.insert("homeRowOrder".to_owned(), o.clone());
            }
            break;
        }
    }

    out
}

fn clean_profile(incoming: &Map<String, Value>, cfg: &PluginConfig) -> Map<String, Value> {
    let mut out = Map::new();
    for (k, v) in incoming {
        if v.is_null() || k.is_empty() {
            continue;
        }
        let mut chars = k.chars();
        let norm_key = match chars.next() {
            Some(first) if first.is_ascii_uppercase() => {
                format!("{}{}", first.to_ascii_lowercase(), chars.as_str())
            }
            _ => k.clone(),
        };
        let canon = match norm_key.as_str() {
            "jellyseerrEnabled" => "seerrEnabled",
            "jellyseerrApiKey" => "seerrApiKey",
            "jellyseerrBlockNsfw" => "seerrBlockNsfw",
            "jellyseerrRows" => "seerrRows",
            other => other,
        };
        out.insert(canon.to_owned(), v.clone());
    }
    if out.get("tmdbApiKey").and_then(Value::as_str) == Some(cfg.tmdb_api_key.as_str())
        && !cfg.tmdb_api_key.is_empty()
    {
        out.remove("tmdbApiKey");
    }
    if out.get("mdblistApiKey").and_then(Value::as_str) == Some(cfg.mdblist_api_key.as_str())
        && !cfg.mdblist_api_key.is_empty()
    {
        out.remove("mdblistApiKey");
    }
    out
}

fn merge_profile(existing: &mut Map<String, Value>, incoming: Map<String, Value>) {
    let has_sections = incoming.contains_key("homeSections");
    if incoming.contains_key("homeRowOrder") && !has_sections {
        existing.remove("homeSections");
    }
    for (k, v) in incoming {
        if let Some(s) = v.as_str() {
            if k.contains("ApiKey") && (s.trim().is_empty() || s == "null") {
                continue;
            }
        }
        existing.insert(k, v);
    }
}

fn parse_case_insensitive_body(req: &Request) -> Result<Map<String, Value>, Response> {
    let Some(bytes) = req.body.as_deref() else {
        return Err(Response::error(400, "Request body is required"));
    };
    let Ok(Value::Object(map)) = serde_json::from_slice::<Value>(bytes) else {
        return Err(Response::error(400, "Invalid JSON object"));
    };
    let mut out = Map::new();
    for (k, v) in map {
        out.insert(k.to_ascii_lowercase(), v);
    }
    Ok(out)
}

fn extract_i64(val: Option<&Value>) -> Option<i64> {
    match val? {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        Value::String(s) => s.trim().parse::<i64>().ok(),
        _ => None,
    }
}


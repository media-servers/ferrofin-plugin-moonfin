use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// Admin-configured plugin settings stored in Ferrofin's `/Plugins/{id}/Configuration`.
/// Accepts both camelCase (Ferrofin/Moonfin JS) and PascalCase (Jellyfin/Moonbase) keys.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PluginConfig {
    #[serde(alias = "EnableSettingsSync")]
    pub enable_settings_sync: bool,
    #[serde(alias = "EnableSeerr", alias = "SeerrEnabled", alias = "seerrEnabled")]
    pub enable_seerr: bool,
    #[serde(alias = "EnableMdbList")]
    pub enable_mdb_list: bool,
    #[serde(alias = "EnableTmdb")]
    pub enable_tmdb: bool,
    #[serde(alias = "EnablePinProtection")]
    pub enable_pin_protection: bool,
    #[serde(alias = "EnableServerMessages")]
    pub enable_server_messages: bool,

    #[serde(alias = "SeerrUrl")]
    pub seerr_url: String,
    #[serde(alias = "SeerrDisplayName")]
    pub seerr_display_name: String,
    #[serde(alias = "SeerrApiKey")]
    pub seerr_api_key: String,

    /// Request backend provider: `"seerr"` (default) or `"holyarrs"`.
    #[serde(alias = "RequestProvider")]
    pub request_provider: String,
    #[serde(alias = "HolyArrsUrl")]
    pub holyarrs_url: String,
    #[serde(alias = "HolyArrsRadarrKey")]
    pub holyarrs_radarr_key: String,
    #[serde(alias = "HolyArrsSonarrKey")]
    pub holyarrs_sonarr_key: String,
    #[serde(alias = "DefaultRadarrProfileId")]
    pub default_radarr_profile_id: Option<i64>,
    #[serde(alias = "DefaultRadarrRootFolder")]
    pub default_radarr_root_folder: String,
    #[serde(alias = "DefaultSonarrProfileId")]
    pub default_sonarr_profile_id: Option<i64>,
    #[serde(alias = "DefaultSonarrRootFolder")]
    pub default_sonarr_root_folder: String,

    #[serde(alias = "MdblistApiKey")]
    pub mdblist_api_key: String,
    #[serde(alias = "TmdbApiKey")]
    pub tmdb_api_key: String,

    /// Optional local Ferrofin URL used as a fallback if the host does not
    /// pre-resolve `user_id` on `plugin-request` and a client sends a token.
    #[serde(alias = "FerrofinLocalUrl")]
    pub ferrofin_local_url: String,

    #[serde(alias = "DefaultUserSettings")]
    pub default_user_settings: Map<String, Value>,
    #[serde(alias = "DefaultDeviceSettings")]
    pub default_device_settings: Map<String, Value>,

    #[serde(alias = "BroadcastMessage")]
    pub broadcast_message: Option<BroadcastConfig>,
}

impl Default for PluginConfig {
    fn default() -> Self {
        Self {
            enable_settings_sync: true,
            enable_seerr: false,
            enable_mdb_list: true,
            enable_tmdb: true,
            enable_pin_protection: true,
            enable_server_messages: true,
            seerr_url: String::new(),
            seerr_display_name: "Seerr".to_owned(),
            seerr_api_key: String::new(),
            request_provider: "seerr".to_owned(),
            holyarrs_url: String::new(),
            holyarrs_radarr_key: String::new(),
            holyarrs_sonarr_key: String::new(),
            default_radarr_profile_id: None,
            default_radarr_root_folder: String::new(),
            default_sonarr_profile_id: None,
            default_sonarr_root_folder: String::new(),
            mdblist_api_key: String::new(),
            tmdb_api_key: String::new(),
            ferrofin_local_url: String::new(),
            default_user_settings: Map::new(),
            default_device_settings: Map::new(),
            broadcast_message: None,
        }
    }
}

impl PluginConfig {
    pub fn from_json_str(raw: &str) -> Self {
        if raw.trim().is_empty() {
            return Self::default();
        }
        serde_json::from_str(raw).unwrap_or_default()
    }

    pub fn is_holyarrs(&self) -> bool {
        self.request_provider
            .trim()
            .eq_ignore_ascii_case("holyarrs")
    }

    pub fn normalized_seerr_url(&self) -> Option<String> {
        normalize_http_url(&self.seerr_url)
    }

    pub fn normalized_holyarrs_url(&self) -> Option<String> {
        normalize_http_url(&self.holyarrs_url)
    }

    pub fn seerr_active(&self) -> bool {
        if !self.enable_seerr {
            return false;
        }
        if self.is_holyarrs() {
            self.normalized_holyarrs_url().is_some()
        } else {
            self.normalized_seerr_url().is_some()
        }
    }

    /// Returns the `seerrUrl` advertised to Moonfin clients.
    /// When `request_provider == "holyarrs"`, points to this plugin's
    /// Ferrofin-mounted route prefix so `/api/v1/*` requests flow through
    /// the WASM translation layer.
    pub fn effective_seerr_url(&self) -> Option<String> {
        if !self.seerr_active() {
            return None;
        }
        if self.is_holyarrs() {
            Some(format!(
                "/Plugins/{}/web/Moonfin/Seerr",
                env!("FERROFIN_PLUGIN_GUID")
            ))
        } else {
            self.normalized_seerr_url()
        }
    }

    pub fn mdblist_active(&self) -> bool {
        self.enable_mdb_list && !self.mdblist_api_key.trim().is_empty()
    }

    pub fn tmdb_active(&self) -> bool {
        self.enable_tmdb && !self.tmdb_api_key.trim().is_empty()
    }

    pub fn defaults_for_profile(&self, profile: &str) -> Map<String, Value> {
        let mut out = self.default_user_settings.clone();
        if profile != "global" {
            if let Some(Value::Object(device)) = self.default_device_settings.get(profile) {
                let has_layout =
                    device.contains_key("homeSections") || device.contains_key("homeRowOrder");
                if has_layout {
                    out.remove("homeSections");
                    out.remove("homeRowOrder");
                }
                for (k, v) in device {
                    if !v.is_null() {
                        out.insert(k.clone(), v.clone());
                    }
                }
            }
        }
        out
    }
}

pub fn normalize_http_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_matches(|c| c == '"' || c == '\'').trim();
    if trimmed.is_empty() {
        return None;
    }
    let with_scheme = if trimmed.contains("://") {
        trimmed.to_owned()
    } else {
        format!("http://{trimmed}")
    };
    let clean = with_scheme.trim_end_matches('/').to_owned();
    let lower = clean.to_ascii_lowercase();
    if (lower.starts_with("http://") || lower.starts_with("https://")) && clean.len() > 8 {
        Some(clean)
    } else {
        None
    }
}

/// Internal representation of an incoming HTTP request (decoupled from WIT types for testing).
#[derive(Debug, Clone)]
pub struct Request {
    pub method: String,
    pub path: String,
    pub query: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
    pub user_id: Option<String>,
    pub is_admin: bool,
    pub is_authenticated: bool,
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    pub fn query_params(&self) -> BTreeMap<String, String> {
        parse_query_string(&self.query)
    }

    pub fn query_param(&self, key: &str) -> Option<String> {
        self.query_params().remove(key)
    }
}

/// Internal representation of an HTTP response.
#[derive(Debug, Clone)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Response {
    pub fn json<T: Serialize>(status: u16, value: &T) -> Self {
        let body = serde_json::to_vec(value)
            .unwrap_or_else(|_| br#"{"error":"Serialization failed"}"#.to_vec());
        Self {
            status,
            headers: vec![("content-type".to_owned(), "application/json".to_owned())],
            body,
        }
    }

    pub fn error(status: u16, message: impl Into<String>) -> Self {
        Self::json(
            status,
            &serde_json::json!({
                "error": message.into(),
                "status": status
            }),
        )
    }

    pub fn redirect(location: String) -> Self {
        Self {
            status: 302,
            headers: vec![
                ("location".to_owned(), location),
                (
                    "cache-control".to_owned(),
                    "public,max-age=86400".to_owned(),
                ),
            ],
            body: Vec::new(),
        }
    }

    pub fn bytes(status: u16, content_type: &str, body: Vec<u8>) -> Self {
        Self {
            status,
            headers: vec![("content-type".to_owned(), content_type.to_owned())],
            body,
        }
    }
}

/// Caller identity resolved by `auth::resolve_caller`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallerIdentity {
    pub user_id: String,
    pub is_admin: bool,
}

/// `/Moonfin/Ping` payload expected by `Moonfin-Core`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PingResponse {
    pub installed: bool,
    pub version: String,
    pub settings_sync_enabled: bool,
    pub server_name: String,
    pub seerr_enabled: bool,
    pub seerr_url: Option<String>,
    pub mdblist_available: bool,
    pub tmdb_available: bool,
    pub tmdb_thumbs_supported: bool,
    pub tmdb_person_links_supported: bool,
    pub tmdb_reviews_supported: bool,
    pub tmdb_details_supported: bool,
    pub discover_charts_supported: bool,
    pub messages_supported: bool,
    pub recommendations_supported: bool,
    pub pin_supported: bool,
    pub client_log_supported: bool,
    pub smart_search_enabled: bool,
    pub calendar_available: bool,
    pub arr_queue_available: bool,
    pub push_supported: bool,
    pub default_settings: Map<String, Value>,
}

/// Admin-configured broadcast message inside `PluginConfig`.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct BroadcastConfig {
    #[serde(alias = "Enabled")]
    pub enabled: bool,
    #[serde(alias = "Id")]
    pub id: String,
    #[serde(alias = "Title")]
    pub title: String,
    #[serde(alias = "Body")]
    pub body: String,
    #[serde(alias = "Color")]
    pub color: String,
    #[serde(alias = "Delivery")]
    pub delivery: String,
    #[serde(alias = "ActionLabel")]
    pub action_label: Option<String>,
    #[serde(alias = "ActionUrl")]
    pub action_url: Option<String>,
    #[serde(alias = "Audience")]
    pub audience: String,
}

/// Server announcement item matching `Moonfin-Client/Plugin` PascalCase wire format.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerMessage {
    #[serde(rename = "Id")]
    pub id: String,
    #[serde(rename = "Title")]
    pub title: String,
    #[serde(rename = "Body")]
    pub body: String,
    #[serde(rename = "Color")]
    pub color: String,
    #[serde(rename = "Delivery")]
    pub delivery: String,
    #[serde(rename = "ActionLabel", skip_serializing_if = "Option::is_none")]
    pub action_label: Option<String>,
    #[serde(rename = "ActionUrl", skip_serializing_if = "Option::is_none")]
    pub action_url: Option<String>,
    #[serde(rename = "StartUtc", skip_serializing_if = "Option::is_none")]
    pub start_utc: Option<String>,
    #[serde(rename = "EndUtc", skip_serializing_if = "Option::is_none")]
    pub end_utc: Option<String>,
    #[serde(rename = "Audience")]
    pub audience: String,
    #[serde(rename = "TargetUserIds")]
    pub target_user_ids: Vec<String>,
    #[serde(rename = "CreatedUtc")]
    pub created_utc: String,
    #[serde(rename = "CreatedByUserId", skip_serializing_if = "Option::is_none")]
    pub created_by_user_id: Option<String>,
}

/// Stored per-user salted SHA-256 PIN record.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PinRecord {
    /// Format: `salt_hex:sha256_hex`
    pub hash: String,
    #[serde(default)]
    pub failed: u32,
    #[serde(default)]
    pub locked_until_epoch: Option<u64>,
    pub updated_epoch: u64,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct PinRequest {
    pub pin: String,
    pub current_pin: String,
}

pub fn parse_query_string(query: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    let q = query.strip_prefix('?').unwrap_or(query);
    if q.is_empty() {
        return map;
    }
    for pair in q.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        map.insert(percent_decode(k), percent_decode(v));
    }
    map
}

pub fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                    out.push((hi << 4) | lo);
                    i += 3;
                    continue;
                }
                out.push(bytes[i]);
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for &b in input.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push('%');
            let hex = hex::encode([b]);
            out.push_str(&hex.to_ascii_uppercase());
        }
    }
    out
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

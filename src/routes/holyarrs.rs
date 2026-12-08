use std::collections::{HashMap, HashSet};

use serde_json::{json, Map, Value};

use crate::http_client::{get_json, HttpBackend};
use crate::models::{percent_encode, CallerIdentity, PluginConfig, Request, Response};

const TMDB_API_BASE: &str = "https://api.themoviedb.org/3";

/// Seerr media availability status codes.
const STATUS_UNKNOWN: u8 = 1;
const STATUS_PROCESSING: u8 = 3;
const STATUS_AVAILABLE: u8 = 5;

pub fn handle_holyarrs_validate<H: HttpBackend>(cfg: &PluginConfig, http: &H) -> Response {
    let Some(base) = cfg.normalized_holyarrs_url() else {
        return Response::json(200, &json!({ "valid": false }));
    };
    if !cfg.enable_seerr {
        return Response::json(200, &json!({ "valid": false }));
    }

    let radarr_ok = if !cfg.holyarrs_radarr_key.trim().is_empty() {
        arr_probe(
            http,
            &format!("{base}/radarr/api/v3/system/status"),
            cfg.holyarrs_radarr_key.trim(),
        )
    } else {
        false
    };
    let sonarr_ok = if !cfg.holyarrs_sonarr_key.trim().is_empty() {
        arr_probe(
            http,
            &format!("{base}/sonarr/api/v3/system/status"),
            cfg.holyarrs_sonarr_key.trim(),
        )
    } else {
        false
    };

    Response::json(200, &json!({ "valid": radarr_ok || sonarr_ok }))
}

fn arr_probe<H: HttpBackend>(http: &H, url: &str, api_key: &str) -> bool {
    let headers = vec![
        ("X-Api-Key".to_owned(), api_key.to_owned()),
        ("Accept".to_owned(), "application/json".to_owned()),
    ];
    http.fetch("GET", url, &headers, None)
        .map(|r| (200..300).contains(&r.status))
        .unwrap_or(false)
}

pub fn handle_holyarrs_seerr<H: HttpBackend>(
    req: &Request,
    subpath: &str,
    caller: &CallerIdentity,
    cfg: &PluginConfig,
    http: &H,
) -> Response {
    let clean = subpath
        .trim_start_matches('/')
        .strip_prefix("api/v1/")
        .unwrap_or_else(|| subpath.trim_start_matches('/'))
        .trim_end_matches('/');
    let lower = clean.to_ascii_lowercase();
    let method = req.method.to_ascii_uppercase();

    match (method.as_str(), lower.as_str()) {
        // 1. Status & Auth Handshake
        ("GET", "status") => Response::json(
            200,
            &json!({
                "version": env!("CARGO_PKG_VERSION"),
                "commitTag": "holyarrs-bridge",
                "updateAvailable": false,
                "commitsBehind": 0,
                "restartRequired": false,
            }),
        ),
        ("GET", "auth/me") | ("POST", "auth/jellyfin") | ("POST", "auth/local") => Response::json(
            200,
            &json!({
                "id": 1,
                "displayName": caller.user_id,
                "userType": 2,
                "permissions": 2,
                "avatar": "",
            }),
        ),

        // 2. Discovery & Search
        ("GET", "discover/movies") => {
            handle_discover_or_search(req, "discover/movie", Some("movie"), cfg, http)
        }
        ("GET", "discover/tv") => {
            handle_discover_or_search(req, "discover/tv", Some("tv"), cfg, http)
        }
        ("GET", "discover/trending") => {
            handle_discover_or_search(req, "trending/all/day", None, cfg, http)
        }
        ("GET", "search") => handle_discover_or_search(req, "search/multi", None, cfg, http),

        // 4. Create Request
        ("POST", "request") => handle_create_request(req, cfg, http),

        // 3. Media Details
        _ => {
            if method == "GET" {
                if let Some(id) = lower.strip_prefix("movie/") {
                    if is_numeric_id(id) {
                        return handle_movie_details(id, cfg, http);
                    }
                }
                if let Some(id) = lower.strip_prefix("tv/") {
                    if is_numeric_id(id) {
                        return handle_tv_details(id, cfg, http);
                    }
                }
            }
            Response::error(
                404,
                format!("HolyArrs Seerr bridge does not implement: {method} /{clean}"),
            )
        }
    }
}

fn is_numeric_id(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn handle_discover_or_search<H: HttpBackend>(
    req: &Request,
    tmdb_path: &str,
    forced_media_type: Option<&str>,
    cfg: &PluginConfig,
    http: &H,
) -> Response {
    let tmdb_key = cfg.tmdb_api_key.trim();
    if tmdb_key.is_empty() {
        return Response::error(503, "TMDB API key is required for HolyArrs discovery");
    }

    let q_params = req.query_params();
    let mut forwarded: Vec<(String, String)> = Vec::new();
    for (k, v) in q_params {
        if !k.eq_ignore_ascii_case("api_key") {
            forwarded.push((k, v));
        }
    }
    let param_refs: Vec<(&str, &str)> = forwarded
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();

    let raw = match tmdb_fetch(http, tmdb_key, tmdb_path, &param_refs) {
        Ok((200..=299, Some(v))) => v,
        Ok((status, _)) => return Response::error(502, format!("TMDB returned status {status}")),
        Err(e) => return Response::error(502, format!("Failed to reach TMDB: {e}")),
    };

    let movie_statuses = fetch_radarr_status_map(cfg, http);
    let tv_statuses = fetch_sonarr_status_map(cfg, http);

    let results: Vec<Value> = raw
        .get("results")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    map_tmdb_list_item(item, forced_media_type, &movie_statuses, &tv_statuses)
                })
                .collect()
        })
        .unwrap_or_default();

    Response::json(
        200,
        &json!({
            "page": raw.get("page").and_then(Value::as_i64).unwrap_or(1),
            "totalPages": raw.get("total_pages").and_then(Value::as_i64).unwrap_or(1),
            "totalResults": raw.get("total_results").and_then(Value::as_i64).unwrap_or(results.len() as i64),
            "results": results,
        }),
    )
}

fn map_tmdb_list_item(
    item: &Value,
    forced_media_type: Option<&str>,
    movie_statuses: &HashMap<i64, u8>,
    tv_statuses: &HashMap<i64, u8>,
) -> Option<Value> {
    let id = item.get("id").and_then(Value::as_i64)?;
    let media_type = forced_media_type
        .or_else(|| item.get("media_type").and_then(Value::as_str))
        .unwrap_or_else(|| {
            if item.get("first_air_date").is_some() || item.get("name").is_some() {
                "tv"
            } else {
                "movie"
            }
        });

    let status = match media_type {
        "tv" => tv_statuses.get(&id).copied().unwrap_or(STATUS_UNKNOWN),
        "movie" => movie_statuses.get(&id).copied().unwrap_or(STATUS_UNKNOWN),
        _ => STATUS_UNKNOWN,
    };

    let mut out = Map::new();
    out.insert("id".to_owned(), json!(id));
    out.insert("mediaType".to_owned(), json!(media_type));
    if let Some(t) = item.get("title") {
        out.insert("title".to_owned(), t.clone());
    }
    if let Some(n) = item.get("name") {
        out.insert("name".to_owned(), n.clone());
    }
    if let Some(ot) = item.get("original_title") {
        out.insert("originalTitle".to_owned(), ot.clone());
    }
    if let Some(on) = item.get("original_name") {
        out.insert("originalName".to_owned(), on.clone());
    }
    if let Some(p) = item.get("poster_path") {
        out.insert("posterPath".to_owned(), p.clone());
    }
    if let Some(b) = item.get("backdrop_path") {
        out.insert("backdropPath".to_owned(), b.clone());
    }
    if let Some(o) = item.get("overview") {
        out.insert("overview".to_owned(), o.clone());
    }
    if let Some(rd) = item.get("release_date") {
        out.insert("releaseDate".to_owned(), rd.clone());
    }
    if let Some(fad) = item.get("first_air_date") {
        out.insert("firstAirDate".to_owned(), fad.clone());
    }
    if let Some(va) = item.get("vote_average") {
        out.insert("voteAverage".to_owned(), va.clone());
    }
    if let Some(vc) = item.get("vote_count") {
        out.insert("voteCount".to_owned(), vc.clone());
    }
    if let Some(g) = item.get("genre_ids") {
        out.insert("genreIds".to_owned(), g.clone());
    }
    if let Some(pop) = item.get("popularity") {
        out.insert("popularity".to_owned(), pop.clone());
    }
    out.insert(
        "mediaInfo".to_owned(),
        json!({
            "tmdbId": id,
            "status": status,
        }),
    );

    Some(Value::Object(out))
}

fn handle_movie_details<H: HttpBackend>(
    tmdb_id_str: &str,
    cfg: &PluginConfig,
    http: &H,
) -> Response {
    let tmdb_key = cfg.tmdb_api_key.trim();
    if tmdb_key.is_empty() {
        return Response::error(503, "TMDB API key is required for movie details");
    }
    let path = format!("movie/{tmdb_id_str}");
    let raw = match tmdb_fetch(
        http,
        tmdb_key,
        &path,
        &[(
            "append_to_response",
            "credits,videos,recommendations,similar",
        )],
    ) {
        Ok((200..=299, Some(v))) => v,
        Ok((404, _)) => return Response::error(404, "Movie not found"),
        Ok((status, _)) => return Response::error(502, format!("TMDB returned status {status}")),
        Err(e) => return Response::error(502, format!("Failed to reach TMDB: {e}")),
    };

    let tmdb_id: i64 = tmdb_id_str.parse().unwrap_or(0);
    let statuses = fetch_radarr_status_map(cfg, http);
    let status = statuses.get(&tmdb_id).copied().unwrap_or(STATUS_UNKNOWN);

    let mut out = map_tmdb_detail_common(&raw);
    if let Some(t) = raw.get("title") {
        out.insert("title".to_owned(), t.clone());
    }
    if let Some(ot) = raw.get("original_title") {
        out.insert("originalTitle".to_owned(), ot.clone());
    }
    if let Some(rd) = raw.get("release_date") {
        out.insert("releaseDate".to_owned(), rd.clone());
    }
    if let Some(rt) = raw.get("runtime") {
        out.insert("runtime".to_owned(), rt.clone());
    }
    out.insert(
        "mediaInfo".to_owned(),
        json!({
            "tmdbId": tmdb_id,
            "status": status,
        }),
    );

    Response::json(200, &Value::Object(out))
}

fn handle_tv_details<H: HttpBackend>(tmdb_id_str: &str, cfg: &PluginConfig, http: &H) -> Response {
    let tmdb_key = cfg.tmdb_api_key.trim();
    if tmdb_key.is_empty() {
        return Response::error(503, "TMDB API key is required for TV details");
    }
    let path = format!("tv/{tmdb_id_str}");
    let raw = match tmdb_fetch(
        http,
        tmdb_key,
        &path,
        &[(
            "append_to_response",
            "credits,videos,recommendations,similar",
        )],
    ) {
        Ok((200..=299, Some(v))) => v,
        Ok((404, _)) => return Response::error(404, "Series not found"),
        Ok((status, _)) => return Response::error(502, format!("TMDB returned status {status}")),
        Err(e) => return Response::error(502, format!("Failed to reach TMDB: {e}")),
    };

    let tmdb_id: i64 = tmdb_id_str.parse().unwrap_or(0);
    let (series_status, season_statuses) = fetch_sonarr_series_detail(tmdb_id, cfg, http);

    let mut out = map_tmdb_detail_common(&raw);
    if let Some(n) = raw.get("name") {
        out.insert("name".to_owned(), n.clone());
    }
    if let Some(on) = raw.get("original_name") {
        out.insert("originalName".to_owned(), on.clone());
    }
    if let Some(fad) = raw.get("first_air_date") {
        out.insert("firstAirDate".to_owned(), fad.clone());
    }
    if let Some(seasons) = raw.get("seasons").and_then(Value::as_array) {
        let mapped: Vec<Value> = seasons
            .iter()
            .map(|s| {
                let mut sm = Map::new();
                if let Some(id) = s.get("id") {
                    sm.insert("id".to_owned(), id.clone());
                }
                if let Some(sn) = s.get("season_number") {
                    sm.insert("seasonNumber".to_owned(), sn.clone());
                }
                if let Some(name) = s.get("name") {
                    sm.insert("name".to_owned(), name.clone());
                }
                if let Some(ec) = s.get("episode_count") {
                    sm.insert("episodeCount".to_owned(), ec.clone());
                }
                if let Some(pp) = s.get("poster_path") {
                    sm.insert("posterPath".to_owned(), pp.clone());
                }
                if let Some(ad) = s.get("air_date") {
                    sm.insert("airDate".to_owned(), ad.clone());
                }
                Value::Object(sm)
            })
            .collect();
        out.insert("seasons".to_owned(), Value::Array(mapped));
    }

    let seasons_info: Vec<Value> = season_statuses
        .into_iter()
        .map(|(num, st)| json!({ "seasonNumber": num, "status": st }))
        .collect();

    out.insert(
        "mediaInfo".to_owned(),
        json!({
            "tmdbId": tmdb_id,
            "status": series_status,
            "seasons": seasons_info,
        }),
    );

    Response::json(200, &Value::Object(out))
}

fn map_tmdb_detail_common(raw: &Value) -> Map<String, Value> {
    let mut out = Map::new();
    for (src, dst) in [
        ("id", "id"),
        ("overview", "overview"),
        ("poster_path", "posterPath"),
        ("backdrop_path", "backdropPath"),
        ("vote_average", "voteAverage"),
        ("vote_count", "voteCount"),
        ("status", "status"),
        ("tagline", "tagline"),
        ("genres", "genres"),
        ("credits", "credits"),
        ("videos", "videos"),
        ("recommendations", "recommendations"),
        ("similar", "similar"),
    ] {
        if let Some(v) = raw.get(src) {
            out.insert(dst.to_owned(), v.clone());
        }
    }
    out
}

fn handle_create_request<H: HttpBackend>(req: &Request, cfg: &PluginConfig, http: &H) -> Response {
    let Some(base) = cfg.normalized_holyarrs_url() else {
        return Response::error(503, "HolyArrs URL is not configured");
    };
    let Some(body_bytes) = req.body.as_deref() else {
        return Response::error(400, "Request body is required");
    };
    let Ok(body) = serde_json::from_slice::<Value>(body_bytes) else {
        return Response::error(400, "Invalid JSON request body");
    };

    let media_type = body
        .get("mediaType")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_ascii_lowercase();
    let Some(media_id) = body.get("mediaId").and_then(Value::as_i64) else {
        return Response::error(400, "mediaId is required");
    };

    match media_type.as_str() {
        "movie" => create_radarr_request(&base, media_id, cfg, http),
        "tv" => {
            let seasons: Option<Vec<i64>> = match body.get("seasons") {
                Some(Value::Array(arr)) => Some(arr.iter().filter_map(Value::as_i64).collect()),
                _ => None,
            };
            create_sonarr_request(&base, media_id, seasons.as_deref(), cfg, http)
        }
        _ => Response::error(400, "mediaType must be 'movie' or 'tv'"),
    }
}

fn create_radarr_request<H: HttpBackend>(
    base: &str,
    tmdb_id: i64,
    cfg: &PluginConfig,
    http: &H,
) -> Response {
    let api_key = cfg.holyarrs_radarr_key.trim();
    if api_key.is_empty() {
        return Response::error(503, "HolyArrs Radarr API key is not configured");
    }
    let headers = arr_headers(api_key);

    let lookup_url = format!("{base}/radarr/api/v3/movie/lookup/tmdb?tmdbId={tmdb_id}");
    let mut movie_obj = match get_json::<_, Value>(http, &lookup_url, &headers) {
        Ok((200..=299, Some(Value::Object(map)))) => map,
        Ok((404, _)) => return Response::error(404, "Movie not found in Radarr lookup"),
        Ok((status, _)) => {
            return Response::error(502, format!("Radarr lookup returned status {status}"))
        }
        Err(e) => return Response::error(502, format!("Failed to reach Radarr lookup: {e}")),
    };

    let profile_id = match cfg.default_radarr_profile_id {
        Some(id) => id,
        None => match resolve_first_profile_id(
            http,
            &format!("{base}/radarr/api/v3/qualityprofile"),
            &headers,
        ) {
            Ok(id) => id,
            Err(resp) => return resp,
        },
    };
    let root_folder = if !cfg.default_radarr_root_folder.trim().is_empty() {
        cfg.default_radarr_root_folder.trim().to_owned()
    } else {
        match resolve_first_root_folder(http, &format!("{base}/radarr/api/v3/rootfolder"), &headers)
        {
            Ok(path) => path,
            Err(resp) => return resp,
        }
    };

    movie_obj.insert("qualityProfileId".to_owned(), json!(profile_id));
    movie_obj.insert("rootFolderPath".to_owned(), json!(root_folder));
    movie_obj.insert("monitored".to_owned(), json!(true));
    movie_obj.insert("addOptions".to_owned(), json!({ "searchForMovie": true }));

    let post_url = format!("{base}/radarr/api/v3/movie");
    let payload = serde_json::to_vec(&Value::Object(movie_obj)).unwrap_or_default();
    match http.fetch("POST", &post_url, &headers, Some(&payload)) {
        Ok(reply) if (200..300).contains(&reply.status) => Response::json(
            201,
            &json!({
                "id": 1,
                "status": 2,
                "type": "movie",
                "media": {
                    "tmdbId": tmdb_id,
                    "status": STATUS_PROCESSING,
                }
            }),
        ),
        Ok(reply) => Response::error(
            502,
            format!("Radarr add movie failed with status {}", reply.status),
        ),
        Err(e) => Response::error(502, format!("Failed to add movie to Radarr: {e}")),
    }
}

fn create_sonarr_request<H: HttpBackend>(
    base: &str,
    tmdb_id: i64,
    requested_seasons: Option<&[i64]>,
    cfg: &PluginConfig,
    http: &H,
) -> Response {
    let api_key = cfg.holyarrs_sonarr_key.trim();
    if api_key.is_empty() {
        return Response::error(503, "HolyArrs Sonarr API key is not configured");
    }
    let headers = arr_headers(api_key);

    let lookup_url = format!("{base}/sonarr/api/v3/series/lookup?term=tmdb:{tmdb_id}");
    let mut series_obj = match get_json::<_, Value>(http, &lookup_url, &headers) {
        Ok((200..=299, Some(Value::Array(mut arr)))) => {
            let Some(Value::Object(first)) = arr.drain(..).next() else {
                return Response::error(404, "Series not found in Sonarr lookup");
            };
            first
        }
        Ok((status, _)) => {
            return Response::error(502, format!("Sonarr lookup returned status {status}"))
        }
        Err(e) => return Response::error(502, format!("Failed to reach Sonarr lookup: {e}")),
    };

    let profile_id = match cfg.default_sonarr_profile_id {
        Some(id) => id,
        None => match resolve_first_profile_id(
            http,
            &format!("{base}/sonarr/api/v3/qualityprofile"),
            &headers,
        ) {
            Ok(id) => id,
            Err(resp) => return resp,
        },
    };
    let root_folder = if !cfg.default_sonarr_root_folder.trim().is_empty() {
        cfg.default_sonarr_root_folder.trim().to_owned()
    } else {
        match resolve_first_root_folder(http, &format!("{base}/sonarr/api/v3/rootfolder"), &headers)
        {
            Ok(path) => path,
            Err(resp) => return resp,
        }
    };

    if let Some(Value::Array(seasons)) = series_obj.get_mut("seasons") {
        let wanted: Option<HashSet<i64>> = requested_seasons
            .filter(|s| !s.is_empty())
            .map(|s| s.iter().copied().collect());
        for season in seasons.iter_mut() {
            if let Some(obj) = season.as_object_mut() {
                let num = obj.get("seasonNumber").and_then(Value::as_i64).unwrap_or(0);
                let monitor = match &wanted {
                    Some(set) => set.contains(&num),
                    None => num > 0,
                };
                obj.insert("monitored".to_owned(), json!(monitor));
            }
        }
    }

    series_obj.insert("qualityProfileId".to_owned(), json!(profile_id));
    series_obj.insert("rootFolderPath".to_owned(), json!(root_folder));
    series_obj.insert("monitored".to_owned(), json!(true));
    series_obj.insert("seasonFolder".to_owned(), json!(true));
    series_obj.insert(
        "addOptions".to_owned(),
        json!({ "searchForMissingEpisodes": true }),
    );

    let post_url = format!("{base}/sonarr/api/v3/series");
    let payload = serde_json::to_vec(&Value::Object(series_obj)).unwrap_or_default();
    match http.fetch("POST", &post_url, &headers, Some(&payload)) {
        Ok(reply) if (200..300).contains(&reply.status) => Response::json(
            201,
            &json!({
                "id": 1,
                "status": 2,
                "type": "tv",
                "media": {
                    "tmdbId": tmdb_id,
                    "status": STATUS_PROCESSING,
                }
            }),
        ),
        Ok(reply) => Response::error(
            502,
            format!("Sonarr add series failed with status {}", reply.status),
        ),
        Err(e) => Response::error(502, format!("Failed to add series to Sonarr: {e}")),
    }
}

fn arr_headers(api_key: &str) -> Vec<(String, String)> {
    vec![
        ("X-Api-Key".to_owned(), api_key.to_owned()),
        ("Content-Type".to_owned(), "application/json".to_owned()),
        ("Accept".to_owned(), "application/json".to_owned()),
    ]
}

fn resolve_first_profile_id<H: HttpBackend>(
    http: &H,
    url: &str,
    headers: &[(String, String)],
) -> Result<i64, Response> {
    let Ok((200..=299, Some(Value::Array(arr)))) = get_json::<_, Value>(http, url, headers) else {
        return Err(Response::error(
            502,
            "Failed to resolve quality profiles from HolyArrs",
        ));
    };
    arr.first()
        .and_then(|v| v.get("id"))
        .and_then(Value::as_i64)
        .ok_or_else(|| Response::error(503, "No quality profiles configured in HolyArrs"))
}

fn resolve_first_root_folder<H: HttpBackend>(
    http: &H,
    url: &str,
    headers: &[(String, String)],
) -> Result<String, Response> {
    let Ok((200..=299, Some(Value::Array(arr)))) = get_json::<_, Value>(http, url, headers) else {
        return Err(Response::error(
            502,
            "Failed to resolve root folders from HolyArrs",
        ));
    };
    arr.first()
        .and_then(|v| v.get("path"))
        .and_then(Value::as_str)
        .map(str::to_owned)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| Response::error(503, "No root folders configured in HolyArrs"))
}

fn fetch_radarr_status_map<H: HttpBackend>(cfg: &PluginConfig, http: &H) -> HashMap<i64, u8> {
    let mut map = HashMap::new();
    let Some(base) = cfg.normalized_holyarrs_url() else {
        return map;
    };
    let key = cfg.holyarrs_radarr_key.trim();
    if key.is_empty() {
        return map;
    }
    let url = format!("{base}/radarr/api/v3/movie");
    let headers = vec![("X-Api-Key".to_owned(), key.to_owned())];
    if let Ok((200..=299, Some(Value::Array(items)))) = get_json::<_, Value>(http, &url, &headers) {
        for item in items {
            if let Some(tmdb_id) = item.get("tmdbId").and_then(Value::as_i64) {
                let has_file = item
                    .get("hasFile")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let status = if has_file {
                    STATUS_AVAILABLE
                } else {
                    STATUS_PROCESSING
                };
                map.insert(tmdb_id, status);
            }
        }
    }
    map
}

fn fetch_sonarr_status_map<H: HttpBackend>(cfg: &PluginConfig, http: &H) -> HashMap<i64, u8> {
    let mut map = HashMap::new();
    let Some(base) = cfg.normalized_holyarrs_url() else {
        return map;
    };
    let key = cfg.holyarrs_sonarr_key.trim();
    if key.is_empty() {
        return map;
    }
    let url = format!("{base}/sonarr/api/v3/series");
    let headers = vec![("X-Api-Key".to_owned(), key.to_owned())];
    if let Ok((200..=299, Some(Value::Array(items)))) = get_json::<_, Value>(http, &url, &headers) {
        for item in items {
            if let Some(tmdb_id) = item.get("tmdbId").and_then(Value::as_i64) {
                let ep_files = item
                    .get("statistics")
                    .and_then(|s| s.get("episodeFileCount"))
                    .and_then(Value::as_i64)
                    .unwrap_or(0);
                let status = if ep_files > 0 {
                    STATUS_AVAILABLE
                } else {
                    STATUS_PROCESSING
                };
                map.insert(tmdb_id, status);
            }
        }
    }
    map
}

fn fetch_sonarr_series_detail<H: HttpBackend>(
    tmdb_id: i64,
    cfg: &PluginConfig,
    http: &H,
) -> (u8, Vec<(i64, u8)>) {
    let Some(base) = cfg.normalized_holyarrs_url() else {
        return (STATUS_UNKNOWN, Vec::new());
    };
    let key = cfg.holyarrs_sonarr_key.trim();
    if key.is_empty() {
        return (STATUS_UNKNOWN, Vec::new());
    }
    let url = format!("{base}/sonarr/api/v3/series");
    let headers = vec![("X-Api-Key".to_owned(), key.to_owned())];
    let Ok((200..=299, Some(Value::Array(items)))) = get_json::<_, Value>(http, &url, &headers)
    else {
        return (STATUS_UNKNOWN, Vec::new());
    };
    let Some(series) = items
        .into_iter()
        .find(|s| s.get("tmdbId").and_then(Value::as_i64) == Some(tmdb_id))
    else {
        return (STATUS_UNKNOWN, Vec::new());
    };

    let ep_files = series
        .get("statistics")
        .and_then(|s| s.get("episodeFileCount"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let overall = if ep_files > 0 {
        STATUS_AVAILABLE
    } else {
        STATUS_PROCESSING
    };

    let mut seasons_out = Vec::new();
    if let Some(seasons) = series.get("seasons").and_then(Value::as_array) {
        for s in seasons {
            let num = s.get("seasonNumber").and_then(Value::as_i64).unwrap_or(0);
            let files = s
                .get("statistics")
                .and_then(|st| st.get("episodeFileCount"))
                .and_then(Value::as_i64)
                .unwrap_or(0);
            let monitored = s.get("monitored").and_then(Value::as_bool).unwrap_or(false);
            let st = if files > 0 {
                STATUS_AVAILABLE
            } else if monitored {
                STATUS_PROCESSING
            } else {
                STATUS_UNKNOWN
            };
            seasons_out.push((num, st));
        }
    }

    (overall, seasons_out)
}

fn tmdb_fetch<H: HttpBackend>(
    http: &H,
    key: &str,
    path: &str,
    params: &[(&str, &str)],
) -> Result<(u16, Option<Value>), String> {
    let mut query_parts: Vec<String> = params
        .iter()
        .map(|(k, v)| format!("{}={}", percent_encode(k), percent_encode(v)))
        .collect();
    let mut headers = Vec::new();
    if key.starts_with("eyJ") {
        headers.push(("Authorization".to_owned(), format!("Bearer {key}")));
    } else {
        query_parts.push(format!("api_key={}", percent_encode(key)));
    }
    let url = format!("{TMDB_API_BASE}/{path}?{}", query_parts.join("&"));
    get_json(http, &url, &headers)
}

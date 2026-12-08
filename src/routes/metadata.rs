use std::collections::HashMap;

use serde_json::{json, Map, Value};

use crate::http_client::{get_json, HttpBackend};
use crate::models::{percent_encode, CallerIdentity, PluginConfig, Request, Response};
use crate::routes::settings::resolve_profile_map;
use crate::store::{KvBackend, Store};

const TMDB_API_BASE: &str = "https://api.themoviedb.org/3";
const TMDB_IMAGE_BASE: &str = "https://image.tmdb.org/t/p/";
const MDBLIST_API_BASE: &str = "https://api.mdblist.com";

const TTL_5M: u64 = 300;
const TTL_6H: u64 = 6 * 3600;
const TTL_24H: u64 = 24 * 3600;
const TTL_7D: u64 = 7 * 24 * 3600;

fn is_valid_provider_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 40
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn tmdb_media_type(req: &Request) -> &'static str {
    if req
        .query_param("type")
        .is_some_and(|t| t.trim().eq_ignore_ascii_case("tv"))
    {
        "tv"
    } else {
        "movie"
    }
}

fn resolve_tmdb_key<S: KvBackend>(
    caller: &CallerIdentity,
    cfg: &PluginConfig,
    store: &Store<S>,
) -> Option<String> {
    if !cfg.enable_tmdb {
        return None;
    }
    let resolved = resolve_profile_map(&caller.user_id, "global", cfg, store);
    let user_key = resolved
        .get("tmdbApiKey")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    user_key.or_else(|| {
        let k = cfg.tmdb_api_key.trim();
        if k.is_empty() {
            None
        } else {
            Some(k.to_owned())
        }
    })
}

fn resolve_mdblist_key<S: KvBackend>(
    req: &Request,
    caller: &CallerIdentity,
    cfg: &PluginConfig,
    store: &Store<S>,
) -> Option<(String, Vec<String>)> {
    if !cfg.enable_mdb_list {
        return None;
    }
    let profile = req
        .query_param("profile")
        .map(|p| p.to_ascii_lowercase())
        .filter(|p| matches!(p.as_str(), "desktop" | "mobile" | "tv"))
        .unwrap_or_else(|| "global".to_owned());
    let resolved = resolve_profile_map(&caller.user_id, &profile, cfg, store);
    let user_key = resolved
        .get("mdblistApiKey")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let key = user_key.or_else(|| {
        let k = cfg.mdblist_api_key.trim();
        if k.is_empty() {
            None
        } else {
            Some(k.to_owned())
        }
    })?;

    let sources = resolved
        .get("mdblistRatingSources")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| {
            vec![
                "imdb".to_owned(),
                "tmdb".to_owned(),
                "tomatoes".to_owned(),
                "metacritic".to_owned(),
            ]
        });

    Some((key, sources))
}

fn tmdb_get<H: HttpBackend>(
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

pub fn handle_mdblist_ratings<S: KvBackend, H: HttpBackend>(
    req: &Request,
    caller: &CallerIdentity,
    cfg: &PluginConfig,
    store: &Store<S>,
    http: &H,
) -> Response {
    let params = req.query_params();
    let typ = params
        .get("type")
        .map(|s| s.trim().to_ascii_lowercase())
        .unwrap_or_default();
    let tmdb_id = params
        .get("tmdbId")
        .map(|s| s.trim().to_owned())
        .unwrap_or_default();

    if typ.is_empty() || tmdb_id.is_empty() {
        return Response::error(400, "Missing required parameters: type, tmdbId");
    }
    if typ != "movie" && typ != "show" {
        return Response::error(400, "Invalid type. Expected: movie or show");
    }
    if !is_valid_provider_id(&tmdb_id) {
        return Response::error(400, "Invalid tmdbId");
    }

    let Some((api_key, sources)) = resolve_mdblist_key(req, caller, cfg, store) else {
        return Response::json(
            200,
            &json!({
                "success": false,
                "error": "No MDBList API key configured",
                "ratings": [],
            }),
        );
    };

    let cache_key = format!("cache:mdblist:{typ}:{tmdb_id}");
    let ratings: Vec<Value> = if let Some(cached) = store.get_cached(&cache_key) {
        cached
    } else {
        let url = format!(
            "{MDBLIST_API_BASE}/tmdb/{}/{}/?apikey={}",
            percent_encode(&typ),
            percent_encode(&tmdb_id),
            percent_encode(&api_key)
        );
        match get_json::<_, Value>(http, &url, &[]) {
            Ok((200..=299, Some(body))) => {
                let list = body
                    .get("ratings")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let _ = store.set_cached(&cache_key, &list, TTL_24H);
                list
            }
            Ok((status, _)) => {
                return Response::json(
                    200,
                    &json!({
                        "success": false,
                        "error": format!("MDBList returned status {status}"),
                        "ratings": [],
                    }),
                );
            }
            Err(e) => {
                return Response::json(
                    200,
                    &json!({
                        "success": false,
                        "error": format!("Failed to reach MDBList: {e}"),
                        "ratings": [],
                    }),
                );
            }
        }
    };

    let filtered = filter_ratings(&ratings, &sources);
    Response::json(200, &json!({ "success": true, "ratings": filtered }))
}

fn filter_ratings(all: &[Value], sources: &[String]) -> Vec<Value> {
    let mut by_source: HashMap<String, &Map<String, Value>> = HashMap::new();
    for item in all {
        if let Some(obj) = item.as_object() {
            if let Some(src) = obj.get("source").and_then(Value::as_str) {
                if !src.is_empty() {
                    by_source.insert(src.to_ascii_lowercase(), obj);
                }
            }
        }
    }

    let mut out = Vec::new();
    for source in sources {
        let mut lookup = source.to_ascii_lowercase();
        if lookup == "rtaudience" || lookup == "tomatoes_audience" {
            lookup = "popcorn".to_owned();
        }
        let Some(r) = by_source.get(&lookup) else {
            continue;
        };
        let mut entry = Map::new();
        entry.insert("source".to_owned(), json!(source));
        if let Some(v) = r.get("value") {
            entry.insert("value".to_owned(), v.clone());
        }
        if let Some(s) = r.get("score") {
            entry.insert("score".to_owned(), s.clone());
        }
        if let Some(votes) = r.get("votes") {
            entry.insert("votes".to_owned(), votes.clone());
        }
        if let Some(url) = r.get("url") {
            entry.insert("url".to_owned(), url.clone());
        }
        out.push(Value::Object(entry));
    }
    out
}

pub fn handle_mdblist_watching_now<S: KvBackend, H: HttpBackend>(
    req: &Request,
    caller: &CallerIdentity,
    cfg: &PluginConfig,
    store: &Store<S>,
    http: &H,
) -> Response {
    let Some((api_key, _)) = resolve_mdblist_key(req, caller, cfg, store) else {
        return Response::json(
            200,
            &json!({
                "error": "No MDBList API key configured",
                "items": [],
            }),
        );
    };

    let cache_key = "cache:mdblist:watching-now";
    if let Some(cached) = store.get_cached::<Value>(cache_key) {
        return Response::json(200, &cached);
    }

    let url = format!(
        "{MDBLIST_API_BASE}/watching/now?apikey={}",
        percent_encode(&api_key)
    );
    match get_json::<_, Value>(http, &url, &[]) {
        Ok((200..=299, Some(body))) => {
            let _ = store.set_cached(cache_key, &body, TTL_5M);
            Response::json(200, &body)
        }
        Ok((status, _)) => Response::json(
            200,
            &json!({
                "error": format!("MDBList returned status {status}"),
                "items": [],
            }),
        ),
        Err(e) => Response::json(
            200,
            &json!({
                "error": format!("Failed to reach MDBList: {e}"),
                "items": [],
            }),
        ),
    }
}

pub fn handle_tmdb_details<S: KvBackend, H: HttpBackend>(
    req: &Request,
    caller: &CallerIdentity,
    cfg: &PluginConfig,
    store: &Store<S>,
    http: &H,
) -> Response {
    let Some(key) = resolve_tmdb_key(caller, cfg, store) else {
        return Response::error(404, "TMDB not configured");
    };
    let params = req.query_params();
    let mut typ = tmdb_media_type(req).to_owned();
    let mut id = params
        .get("tmdbId")
        .map(|s| s.trim().to_owned())
        .unwrap_or_default();
    let imdb = params
        .get("imdbId")
        .map(|s| s.trim().to_owned())
        .unwrap_or_default();

    if (id.is_empty() && imdb.is_empty())
        || (!id.is_empty() && !is_valid_provider_id(&id))
        || (!imdb.is_empty() && !is_valid_provider_id(&imdb))
    {
        return Response::error(400, "Invalid or missing tmdbId/imdbId");
    }

    if id.is_empty() {
        let Some((found_type, found_id)) = tmdb_find_by_imdb(&key, &imdb, store, http) else {
            return Response::error(404, "Title not found on TMDB");
        };
        typ = found_type;
        id = found_id;
    }

    let cache_key = format!("cache:tmdb:details:{typ}:{id}");
    if let Some(cached) = store.get_cached::<Value>(&cache_key) {
        return Response::json(200, &cached);
    }

    let path = format!("{typ}/{id}");
    let query = [
        ("language", "en"),
        ("append_to_response", "images,videos"),
        ("include_image_language", "en,null"),
        ("include_video_language", "en,null"),
    ];
    match tmdb_get(http, &key, &path, &query) {
        Ok((200..=299, Some(raw))) => {
            let out = build_title_details(&raw);
            let _ = store.set_cached(&cache_key, &out, TTL_24H);
            Response::json(200, &out)
        }
        Ok((404, _)) => Response::error(404, "Title not found"),
        Ok((status, _)) => Response::error(502, format!("TMDB returned status {status}")),
        Err(e) => Response::error(502, format!("Failed to reach TMDB: {e}")),
    }
}

fn build_title_details(raw: &Value) -> Value {
    let mut out = Map::new();
    if let Some(overview) = raw
        .get("overview")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        out.insert("overview".to_owned(), json!(overview.trim()));
    }
    if raw.get("vote_count").and_then(Value::as_f64).unwrap_or(0.0) > 0.0 {
        if let Some(avg) = raw.get("vote_average").and_then(Value::as_f64) {
            out.insert("rating".to_owned(), json!((avg * 10.0).round() / 10.0));
        }
    }
    let genres: Vec<String> = raw
        .get("genres")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|g| g.get("name").and_then(Value::as_str))
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    out.insert("genres".to_owned(), json!(genres));

    let runtime_mins = raw.get("runtime").and_then(Value::as_i64).or_else(|| {
        raw.get("episode_run_time")
            .and_then(Value::as_array)
            .and_then(|a| a.first())
            .and_then(Value::as_i64)
    });
    if let Some(mins) = runtime_mins.filter(|&m| m > 0) {
        out.insert("runTimeTicks".to_owned(), json!(mins * 600_000_000));
    }

    if let Some(backdrop) = pick_backdrop(raw) {
        out.insert("backdropPath".to_owned(), json!(backdrop));
    }
    if let Some(logo) = pick_logo(raw) {
        out.insert("logoPath".to_owned(), json!(logo));
    }
    if let Some(trailer) = pick_trailer_url(raw) {
        out.insert("trailerUrl".to_owned(), json!(trailer));
    }
    Value::Object(out)
}

fn pick_backdrop(raw: &Value) -> Option<String> {
    if let Some(backdrops) = raw
        .get("images")
        .and_then(|i| i.get("backdrops"))
        .and_then(Value::as_array)
    {
        for b in backdrops {
            let lang = b.get("iso_639_1").and_then(Value::as_str).unwrap_or("");
            if lang.is_empty() {
                if let Some(path) = b
                    .get("file_path")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    return Some(path.to_owned());
                }
            }
        }
    }
    raw.get("backdrop_path")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn pick_logo(raw: &Value) -> Option<String> {
    let logos = raw
        .get("images")
        .and_then(|i| i.get("logos"))
        .and_then(Value::as_array)?;
    for want_lang in ["en", ""] {
        for l in logos {
            let lang = l.get("iso_639_1").and_then(Value::as_str).unwrap_or("");
            if lang == want_lang {
                if let Some(path) = l.get("file_path").and_then(Value::as_str) {
                    if !path.is_empty() && !path.to_ascii_lowercase().ends_with(".svg") {
                        return Some(path.to_owned());
                    }
                }
            }
        }
    }
    None
}

fn pick_trailer_url(raw: &Value) -> Option<String> {
    let results = raw
        .get("videos")
        .and_then(|v| v.get("results"))
        .and_then(Value::as_array)?;
    let mut best: Option<(i32, &str)> = None;
    for v in results {
        let site = v.get("site").and_then(Value::as_str).unwrap_or("");
        let kind = v.get("type").and_then(Value::as_str).unwrap_or("");
        let key = v.get("key").and_then(Value::as_str).unwrap_or("");
        if !site.eq_ignore_ascii_case("YouTube")
            || key.is_empty()
            || (kind != "Trailer" && kind != "Teaser")
        {
            continue;
        }
        let mut rank = 0;
        if kind != "Trailer" {
            rank += 4;
        }
        if v.get("official").and_then(Value::as_bool) != Some(true) {
            rank += 2;
        }
        if v.get("iso_639_1").and_then(Value::as_str) != Some("en") {
            rank += 1;
        }
        if best.is_none_or(|(best_rank, _)| rank < best_rank) {
            best = Some((rank, key));
        }
    }
    best.map(|(_, k)| format!("https://www.youtube.com/watch?v={k}"))
}

fn tmdb_find_by_imdb<S: KvBackend, H: HttpBackend>(
    key: &str,
    imdb: &str,
    store: &Store<S>,
    http: &H,
) -> Option<(String, String)> {
    let cache_key = format!("cache:tmdb:find:{imdb}");
    if let Some((t, i)) = store.get_cached::<(String, String)>(&cache_key) {
        return Some((t, i));
    }
    let path = format!("find/{imdb}");
    let (_, Some(data)) = tmdb_get(http, key, &path, &[("external_source", "imdb_id")]).ok()?
    else {
        return None;
    };
    for (field, kind) in [("movie_results", "movie"), ("tv_results", "tv")] {
        if let Some(hits) = data.get(field).and_then(Value::as_array) {
            if let Some(id) = hits
                .first()
                .and_then(|h| h.get("id"))
                .and_then(Value::as_i64)
            {
                let res = (kind.to_owned(), id.to_string());
                let _ = store.set_cached(&cache_key, &res, TTL_7D);
                return Some(res);
            }
        }
    }
    None
}

pub fn handle_tmdb_companies<S: KvBackend, H: HttpBackend>(
    req: &Request,
    caller: &CallerIdentity,
    cfg: &PluginConfig,
    store: &Store<S>,
    http: &H,
) -> Response {
    let Some(tmdb_id) = req
        .query_param("tmdbId")
        .map(|s| s.trim().to_owned())
        .filter(|s| is_valid_provider_id(s))
    else {
        return Response::error(400, "Missing or invalid tmdbId");
    };
    let Some(key) = resolve_tmdb_key(caller, cfg, store) else {
        return Response::json(
            200,
            &json!({ "success": false, "error": "No TMDB API key configured" }),
        );
    };
    let typ = tmdb_media_type(req);
    let cache_key = format!("cache:tmdb:companies:{typ}:{tmdb_id}");
    if let Some(cached) = store.get_cached::<Value>(&cache_key) {
        return Response::json(200, &cached);
    }

    let path = format!("{typ}/{tmdb_id}");
    match tmdb_get(http, &key, &path, &[]) {
        Ok((200..=299, Some(raw))) => {
            let mut companies = Vec::new();
            let push_list = |arr: Option<&Vec<Value>>, sign: i64, out: &mut Vec<Value>| {
                if let Some(items) = arr {
                    for c in items {
                        let Some(cid) = c.get("id").and_then(Value::as_i64) else {
                            continue;
                        };
                        let Some(name) = c
                            .get("name")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                        else {
                            continue;
                        };
                        let mut obj = Map::new();
                        obj.insert("id".to_owned(), json!(cid * sign));
                        obj.insert("name".to_owned(), json!(name));
                        if let Some(logo) = c
                            .get("logo_path")
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                        {
                            obj.insert("hasLogo".to_owned(), json!(true));
                            obj.insert(
                                "logoUrl".to_owned(),
                                json!(format!("{TMDB_IMAGE_BASE}w500{logo}")),
                            );
                        } else {
                            obj.insert("hasLogo".to_owned(), json!(false));
                        }
                        out.push(Value::Object(obj));
                    }
                }
            };
            push_list(
                raw.get("production_companies").and_then(Value::as_array),
                1,
                &mut companies,
            );
            push_list(
                raw.get("networks").and_then(Value::as_array),
                -1,
                &mut companies,
            );

            let body = json!({ "success": true, "companies": companies });
            let _ = store.set_cached(&cache_key, &body, TTL_7D);
            Response::json(200, &body)
        }
        Ok((status, _)) => Response::json(
            200,
            &json!({ "success": false, "error": format!("TMDB returned status {status}") }),
        ),
        Err(e) => Response::json(
            200,
            &json!({ "success": false, "error": format!("Failed to reach TMDB: {e}") }),
        ),
    }
}

pub fn handle_tmdb_studio_logos() -> Response {
    Response::json(200, &json!({ "success": true, "logos": {} }))
}

pub fn handle_tmdb_studio_image<S: KvBackend, H: HttpBackend>(
    company_id_str: &str,
    caller: &CallerIdentity,
    cfg: &PluginConfig,
    store: &Store<S>,
    http: &H,
) -> Response {
    let Ok(cid) = company_id_str.trim().parse::<i64>() else {
        return Response::error(400, "Invalid companyId");
    };
    let Some(key) = resolve_tmdb_key(caller, cfg, store) else {
        return Response::error(404, "TMDB not configured");
    };
    let (kind, abs_id) = if cid < 0 {
        ("network", cid.unsigned_abs())
    } else {
        ("company", cid as u64)
    };
    let cache_key = format!("cache:tmdb:studio:{kind}:{abs_id}");
    if let Some(logo_path) = store.get_cached::<String>(&cache_key) {
        return Response::redirect(format!("{TMDB_IMAGE_BASE}w500{logo_path}"));
    }

    let path = format!("{kind}/{abs_id}");
    match tmdb_get(http, &key, &path, &[]) {
        Ok((200..=299, Some(raw))) => {
            if let Some(logo) = raw
                .get("logo_path")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                let _ = store.set_cached(&cache_key, &logo.to_owned(), TTL_7D);
                Response::redirect(format!("{TMDB_IMAGE_BASE}w500{logo}"))
            } else {
                Response::error(404, "Studio logo not found")
            }
        }
        _ => Response::error(404, "Studio logo not found"),
    }
}

pub fn handle_tmdb_episode<S: KvBackend, H: HttpBackend>(
    req: &Request,
    caller: &CallerIdentity,
    cfg: &PluginConfig,
    store: &Store<S>,
    http: &H,
) -> Response {
    let Some(tmdb_id) = req
        .query_param("tmdbId")
        .map(|s| s.trim().to_owned())
        .filter(|s| is_valid_provider_id(s))
    else {
        return Response::error(400, "Missing or invalid tmdbId");
    };
    let Some(key) = resolve_tmdb_key(caller, cfg, store) else {
        return Response::json(
            200,
            &json!({ "success": false, "error": "No TMDB API key configured" }),
        );
    };
    let season: i64 = req
        .query_param("season")
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let episode: i64 = req
        .query_param("episode")
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);

    let cache_key = format!("cache:tmdb:ep:{tmdb_id}:{season}:{episode}");
    if let Some(cached) = store.get_cached::<Value>(&cache_key) {
        return Response::json(200, &cached);
    }

    let path = format!("tv/{tmdb_id}/season/{season}/episode/{episode}");
    match tmdb_get(http, &key, &path, &[]) {
        Ok((200..=299, Some(ep))) => {
            let out = episode_out(&ep);
            let _ = store.set_cached(&cache_key, &out, TTL_24H);
            Response::json(200, &out)
        }
        Ok((status, _)) => Response::json(
            200,
            &json!({ "success": false, "error": format!("TMDB returned status {status}") }),
        ),
        Err(e) => Response::json(
            200,
            &json!({ "success": false, "error": format!("Failed to reach TMDB: {e}") }),
        ),
    }
}

pub fn handle_tmdb_season<S: KvBackend, H: HttpBackend>(
    req: &Request,
    caller: &CallerIdentity,
    cfg: &PluginConfig,
    store: &Store<S>,
    http: &H,
) -> Response {
    let Some(tmdb_id) = req
        .query_param("tmdbId")
        .map(|s| s.trim().to_owned())
        .filter(|s| is_valid_provider_id(s))
    else {
        return Response::error(400, "Missing or invalid tmdbId");
    };
    let Some(key) = resolve_tmdb_key(caller, cfg, store) else {
        return Response::json(
            200,
            &json!({ "success": false, "error": "No TMDB API key configured" }),
        );
    };
    let season: i64 = req
        .query_param("season")
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);

    let cache_key = format!("cache:tmdb:season:{tmdb_id}:{season}");
    if let Some(cached) = store.get_cached::<Value>(&cache_key) {
        return Response::json(200, &cached);
    }

    let path = format!("tv/{tmdb_id}/season/{season}");
    match tmdb_get(http, &key, &path, &[]) {
        Ok((200..=299, Some(raw))) => {
            let episodes: Vec<Value> = raw
                .get("episodes")
                .and_then(Value::as_array)
                .map(|arr| arr.iter().map(episode_out).collect())
                .unwrap_or_default();
            let mut body = Map::new();
            body.insert("success".to_owned(), json!(true));
            if let Some(name) = raw.get("name").filter(|v| !v.is_null()) {
                body.insert("seasonName".to_owned(), name.clone());
            }
            body.insert("episodes".to_owned(), Value::Array(episodes));
            let val = Value::Object(body);
            let _ = store.set_cached(&cache_key, &val, TTL_24H);
            Response::json(200, &val)
        }
        Ok((status, _)) => Response::json(
            200,
            &json!({ "success": false, "error": format!("TMDB returned status {status}") }),
        ),
        Err(e) => Response::json(
            200,
            &json!({ "success": false, "error": format!("Failed to reach TMDB: {e}") }),
        ),
    }
}

fn episode_out(ep: &Value) -> Value {
    let mut m = Map::new();
    m.insert("success".to_owned(), json!(true));
    for (src, dst) in [
        ("vote_average", "voteAverage"),
        ("vote_count", "voteCount"),
        ("name", "name"),
        ("air_date", "airDate"),
        ("season_number", "seasonNumber"),
        ("episode_number", "episodeNumber"),
        ("still_path", "stillPath"),
    ] {
        if let Some(v) = ep.get(src).filter(|v| !v.is_null()) {
            m.insert(dst.to_owned(), v.clone());
        }
    }
    Value::Object(m)
}

pub fn handle_tmdb_next_episode<S: KvBackend, H: HttpBackend>(
    req: &Request,
    caller: &CallerIdentity,
    cfg: &PluginConfig,
    store: &Store<S>,
    http: &H,
) -> Response {
    let Some(tmdb_id) = req
        .query_param("tmdbId")
        .map(|s| s.trim().to_owned())
        .filter(|s| is_valid_provider_id(s))
    else {
        return Response::error(400, "Missing or invalid tmdbId");
    };
    let Some(key) = resolve_tmdb_key(caller, cfg, store) else {
        return Response::json(
            200,
            &json!({ "success": false, "error": "No TMDB API key configured" }),
        );
    };
    let cache_key = format!("cache:tmdb:next:{tmdb_id}");
    if let Some(cached) = store.get_cached::<Value>(&cache_key) {
        return Response::json(200, &cached);
    }

    let path = format!("tv/{tmdb_id}");
    match tmdb_get(http, &key, &path, &[]) {
        Ok((200..=299, Some(raw))) => {
            let mut m = Map::new();
            if let Some(next) = raw.get("next_episode_to_air").and_then(Value::as_object) {
                m.insert("success".to_owned(), json!(true));
                for (src, dst) in [
                    ("air_date", "airDate"),
                    ("season_number", "seasonNumber"),
                    ("episode_number", "episodeNumber"),
                    ("name", "name"),
                ] {
                    if let Some(v) = next.get(src).filter(|v| !v.is_null()) {
                        m.insert(dst.to_owned(), v.clone());
                    }
                }
            } else {
                m.insert("success".to_owned(), json!(false));
            }
            let val = Value::Object(m);
            let _ = store.set_cached(&cache_key, &val, TTL_6H);
            Response::json(200, &val)
        }
        Ok((status, _)) => Response::json(
            200,
            &json!({ "success": false, "error": format!("TMDB returned status {status}") }),
        ),
        Err(e) => Response::json(
            200,
            &json!({ "success": false, "error": format!("Failed to reach TMDB: {e}") }),
        ),
    }
}

pub fn handle_tmdb_person_links<S: KvBackend, H: HttpBackend>(
    req: &Request,
    caller: &CallerIdentity,
    cfg: &PluginConfig,
    store: &Store<S>,
    http: &H,
) -> Response {
    let Some(tmdb_id) = req
        .query_param("tmdbId")
        .map(|s| s.trim().to_owned())
        .filter(|s| is_valid_provider_id(s))
    else {
        return Response::error(400, "Missing or invalid tmdbId");
    };
    let Some(key) = resolve_tmdb_key(caller, cfg, store) else {
        return Response::json(
            200,
            &json!({ "success": false, "error": "No TMDB API key configured" }),
        );
    };
    let cache_key = format!("cache:tmdb:person:{tmdb_id}");
    if let Some(cached) = store.get_cached::<Value>(&cache_key) {
        return Response::json(200, &cached);
    }

    let path = format!("person/{tmdb_id}");
    match tmdb_get(http, &key, &path, &[("append_to_response", "external_ids")]) {
        Ok((200..=299, Some(raw))) => {
            let ext = raw.get("external_ids").and_then(Value::as_object);
            let mut m = Map::new();
            m.insert("success".to_owned(), json!(true));
            if let Some(imdb) = raw
                .get("imdb_id")
                .and_then(Value::as_str)
                .or_else(|| ext.and_then(|e| e.get("imdb_id")).and_then(Value::as_str))
                .filter(|s| !s.is_empty())
            {
                m.insert("imdbId".to_owned(), json!(imdb));
            }
            if let Some(hp) = raw
                .get("homepage")
                .and_then(Value::as_str)
                .filter(|s| s.starts_with("http://") || s.starts_with("https://"))
            {
                m.insert("homepage".to_owned(), json!(hp));
            }
            for (src, dst) in [
                ("instagram_id", "instagram"),
                ("twitter_id", "twitter"),
                ("facebook_id", "facebook"),
                ("tiktok_id", "tiktok"),
                ("youtube_id", "youtube"),
            ] {
                if let Some(val) = ext
                    .and_then(|e| e.get(src))
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                {
                    m.insert(dst.to_owned(), json!(val.trim()));
                }
            }
            let val = Value::Object(m);
            let _ = store.set_cached(&cache_key, &val, TTL_24H);
            Response::json(200, &val)
        }
        Ok((status, _)) => Response::json(
            200,
            &json!({ "success": false, "error": format!("TMDB returned status {status}") }),
        ),
        Err(e) => Response::json(
            200,
            &json!({ "success": false, "error": format!("Failed to reach TMDB: {e}") }),
        ),
    }
}

pub fn handle_tmdb_reviews<S: KvBackend, H: HttpBackend>(
    req: &Request,
    caller: &CallerIdentity,
    cfg: &PluginConfig,
    store: &Store<S>,
    http: &H,
) -> Response {
    let Some(tmdb_id) = req
        .query_param("tmdbId")
        .map(|s| s.trim().to_owned())
        .filter(|s| is_valid_provider_id(s))
    else {
        return Response::error(400, "Missing or invalid tmdbId");
    };
    let Some(key) = resolve_tmdb_key(caller, cfg, store) else {
        return Response::json(
            200,
            &json!({ "success": false, "error": "No TMDB API key configured" }),
        );
    };
    let typ = tmdb_media_type(req);
    let lang = req
        .query_param("language")
        .filter(|l| l.len() >= 2 && l.len() <= 5)
        .unwrap_or_else(|| "en-US".to_owned());

    let cache_key = format!("cache:tmdb:reviews:{typ}:{tmdb_id}:{lang}");
    if let Some(cached) = store.get_cached::<Value>(&cache_key) {
        return Response::json(200, &cached);
    }

    let path = format!("{typ}/{tmdb_id}/reviews");
    match tmdb_get(http, &key, &path, &[("language", &lang)]) {
        Ok((200..=299, Some(raw))) => {
            let total = raw
                .get("total_results")
                .and_then(Value::as_i64)
                .unwrap_or(0);
            let reviews: Vec<Value> = raw
                .get("results")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|rv| {
                            let content = rv.get("content").and_then(Value::as_str)?.trim();
                            if content.is_empty() {
                                return None;
                            }
                            let details = rv.get("author_details").and_then(Value::as_object);
                            let author = details
                                .and_then(|d| d.get("name").and_then(Value::as_str))
                                .filter(|s| !s.trim().is_empty())
                                .or_else(|| rv.get("author").and_then(Value::as_str))
                                .unwrap_or("Anonymous");
                            let mut obj = Map::new();
                            if let Some(id) = rv.get("id").and_then(Value::as_str) {
                                obj.insert("id".to_owned(), json!(id));
                            }
                            obj.insert("author".to_owned(), json!(author));
                            if let Some(rating) = details.and_then(|d| d.get("rating")) {
                                if !rating.is_null() {
                                    obj.insert("rating".to_owned(), rating.clone());
                                }
                            }
                            obj.insert("content".to_owned(), json!(content));
                            if let Some(created) = rv.get("created_at").and_then(Value::as_str) {
                                obj.insert("createdAt".to_owned(), json!(created));
                            }
                            if let Some(url) = rv.get("url").and_then(Value::as_str) {
                                obj.insert("url".to_owned(), json!(url));
                            }
                            Some(Value::Object(obj))
                        })
                        .collect()
                })
                .unwrap_or_default();

            let body = json!({
                "success": true,
                "totalResults": total,
                "reviews": reviews,
            });
            let _ = store.set_cached(&cache_key, &body, TTL_24H);
            Response::json(200, &body)
        }
        Ok((status, _)) => Response::json(
            200,
            &json!({ "success": false, "error": format!("TMDB returned status {status}") }),
        ),
        Err(e) => Response::json(
            200,
            &json!({ "success": false, "error": format!("Failed to reach TMDB: {e}") }),
        ),
    }
}

pub fn handle_tmdb_thumb<S: KvBackend, H: HttpBackend>(
    req: &Request,
    caller: &CallerIdentity,
    cfg: &PluginConfig,
    store: &Store<S>,
    http: &H,
) -> Response {
    let Some(key) = resolve_tmdb_key(caller, cfg, store) else {
        return Response::error(404, "TMDB not configured");
    };
    let params = req.query_params();
    let mut typ = tmdb_media_type(req).to_owned();
    let mut id = params
        .get("tmdbId")
        .map(|s| s.trim().to_owned())
        .unwrap_or_default();
    let imdb = params
        .get("imdbId")
        .map(|s| s.trim().to_owned())
        .unwrap_or_default();

    if id.is_empty() && !imdb.is_empty() && is_valid_provider_id(&imdb) {
        if let Some((ft, fid)) = tmdb_find_by_imdb(&key, &imdb, store, http) {
            typ = ft;
            id = fid;
        }
    }
    if !is_valid_provider_id(&id) {
        return Response::error(404, "Thumbnail not found");
    }

    let cache_key = format!("cache:tmdb:thumb:{typ}:{id}");
    if let Some(path) = store.get_cached::<String>(&cache_key) {
        return Response::redirect(format!("{TMDB_IMAGE_BASE}w1280{path}"));
    }

    let path = format!("{typ}/{id}");
    match tmdb_get(
        http,
        &key,
        &path,
        &[
            ("append_to_response", "images"),
            ("include_image_language", "en,null"),
        ],
    ) {
        Ok((200..=299, Some(raw))) => {
            if let Some(bg) = pick_backdrop(&raw) {
                let _ = store.set_cached(&cache_key, &bg, TTL_7D);
                Response::redirect(format!("{TMDB_IMAGE_BASE}w1280{bg}"))
            } else {
                Response::error(404, "Thumbnail not found")
            }
        }
        _ => Response::error(404, "Thumbnail not found"),
    }
}

pub fn handle_custom_rows<S: KvBackend, H: HttpBackend>(
    req: &Request,
    caller: &CallerIdentity,
    cfg: &PluginConfig,
    store: &Store<S>,
    http: &H,
) -> Response {
    let q = req.query_params();
    let source = q
        .get("source")
        .map(|s| s.trim().to_ascii_lowercase())
        .unwrap_or_default();
    let typ = q
        .get("type")
        .map(|s| s.trim().to_ascii_lowercase())
        .unwrap_or_default();
    let raw_params = q.get("params").cloned().unwrap_or_default();

    if source.is_empty() || typ.is_empty() || raw_params.trim().is_empty() {
        return Response::error(400, "Missing required parameters: source, type, params");
    }
    let Ok(parsed_params) = serde_json::from_str::<Map<String, Value>>(&raw_params) else {
        return Response::error(400, "params must be a JSON object");
    };

    let cache_key = format!("cache:row:{source}:{typ}:{raw_params}");
    if let Some(cached) = store.get_cached::<Value>(&cache_key) {
        return Response::json(200, &cached);
    }

    match source.as_str() {
        "tmdb" | "tmdb_chart" | "tmdb_discover" => {
            let Some(key) = resolve_tmdb_key(caller, cfg, store) else {
                return Response::error(503, "TMDB API key not configured");
            };
            let media = if typ == "show" || typ == "tv" || typ == "series" {
                "tv"
            } else {
                "movie"
            };
            let endpoint = parsed_params
                .get("endpoint")
                .and_then(Value::as_str)
                .map(|e| e.trim_start_matches('/').to_owned())
                .unwrap_or_else(|| format!("discover/{media}"));

            let mut kv_pairs: Vec<(String, String)> = Vec::new();
            for (k, v) in &parsed_params {
                if k == "endpoint" || k.starts_with('_') {
                    continue;
                }
                if let Some(s) = v.as_str() {
                    kv_pairs.push((k.clone(), s.to_owned()));
                } else if v.is_number() || v.is_boolean() {
                    kv_pairs.push((k.clone(), v.to_string()));
                }
            }
            let ref_pairs: Vec<(&str, &str)> = kv_pairs
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_str()))
                .collect();

            match tmdb_get(http, &key, &endpoint, &ref_pairs) {
                Ok((200..=299, Some(raw))) => {
                    let items: Vec<Value> = raw
                        .get("results")
                        .and_then(Value::as_array)
                        .map(|arr| {
                            arr.iter()
                                .enumerate()
                                .filter_map(|(idx, it)| {
                                    let id = it.get("id")?.as_i64()?;
                                    let name = it
                                        .get("title")
                                        .or_else(|| it.get("name"))
                                        .and_then(Value::as_str)?;
                                    let mut obj = Map::new();
                                    obj.insert("name".to_owned(), json!(name));
                                    obj.insert(
                                        "type".to_owned(),
                                        json!(if media == "tv" { "Series" } else { "Movie" }),
                                    );
                                    obj.insert("rank".to_owned(), json!(idx + 1));
                                    obj.insert(
                                        "providerIds".to_owned(),
                                        json!({ "Tmdb": id.to_string() }),
                                    );
                                    if let Some(ov) = it.get("overview").and_then(Value::as_str) {
                                        obj.insert("overview".to_owned(), json!(ov));
                                    }
                                    if let Some(p) = it.get("poster_path").and_then(Value::as_str) {
                                        obj.insert(
                                            "posterUrl".to_owned(),
                                            json!(format!("{TMDB_IMAGE_BASE}w500{p}")),
                                        );
                                    }
                                    if let Some(b) = it.get("backdrop_path").and_then(Value::as_str)
                                    {
                                        obj.insert(
                                            "backdropUrl".to_owned(),
                                            json!(format!("{TMDB_IMAGE_BASE}w1280{b}")),
                                        );
                                    }
                                    if let Some(r) = it.get("vote_average").and_then(Value::as_f64)
                                    {
                                        obj.insert("rating".to_owned(), json!(r));
                                    }
                                    Some(Value::Object(obj))
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    let body = json!({ "items": items });
                    let _ = store.set_cached(&cache_key, &body, TTL_6H);
                    Response::json(200, &body)
                }
                Ok((status, _)) => Response::error(502, format!("TMDB returned status {status}")),
                Err(e) => Response::error(502, format!("Failed to reach TMDB: {e}")),
            }
        }
        _ => Response::json(200, &json!({ "items": [] })),
    }
}

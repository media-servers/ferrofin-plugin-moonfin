use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use serde_json::{json, Value};

use crate::auth::extract_token;
use crate::http_client::{HttpBackend, HttpReply};
use crate::models::{BroadcastConfig, PluginConfig, Request, Response};
use crate::route_request;
use crate::store::{KvBackend, Store};

struct MemKv {
    data: RefCell<HashMap<String, Vec<u8>>>,
    now: Cell<u64>,
}

impl MemKv {
    fn new(now: u64) -> Self {
        Self {
            data: RefCell::new(HashMap::new()),
            now: Cell::new(now),
        }
    }

    fn advance(&self, secs: u64) {
        self.now.set(self.now.get() + secs);
    }
}

impl KvBackend for MemKv {
    fn get_raw(&self, key: &str) -> Option<Vec<u8>> {
        self.data.borrow().get(key).cloned()
    }

    fn set_raw(&self, key: &str, value: Option<&[u8]>) -> Result<(), String> {
        let mut map = self.data.borrow_mut();
        match value {
            Some(v) => {
                map.insert(key.to_owned(), v.to_vec());
            }
            None => {
                map.remove(key);
            }
        }
        Ok(())
    }

    fn now_secs(&self) -> u64 {
        self.now.get()
    }
}

type MockHandler = Box<dyn Fn(&str, &str, &[(String, String)], Option<&[u8]>) -> HttpReply>;

struct MockHttp {
    calls: RefCell<Vec<(String, String, Vec<(String, String)>)>>,
    handler: MockHandler,
}

impl MockHttp {
    fn new<F>(f: F) -> Self
    where
        F: Fn(&str, &str, &[(String, String)], Option<&[u8]>) -> HttpReply + 'static,
    {
        Self {
            calls: RefCell::new(Vec::new()),
            handler: Box::new(f),
        }
    }

    fn call_count(&self) -> usize {
        self.calls.borrow().len()
    }
}

impl HttpBackend for MockHttp {
    fn fetch(
        &self,
        method: &str,
        url: &str,
        headers: &[(String, String)],
        body: Option<&[u8]>,
    ) -> Result<HttpReply, String> {
        self.calls
            .borrow_mut()
            .push((method.to_owned(), url.to_owned(), headers.to_vec()));
        Ok((self.handler)(method, url, headers, body))
    }
}

fn authed_req(method: &str, path: &str, user_id: &str, is_admin: bool) -> Request {
    Request {
        method: method.to_owned(),
        path: path.to_owned(),
        query: String::new(),
        headers: Vec::new(),
        body: None,
        user_id: Some(user_id.to_owned()),
        is_admin,
        is_authenticated: true,
    }
}

fn anon_req(method: &str, path: &str) -> Request {
    Request {
        method: method.to_owned(),
        path: path.to_owned(),
        query: String::new(),
        headers: Vec::new(),
        body: None,
        user_id: None,
        is_admin: false,
        is_authenticated: false,
    }
}

fn json_body(resp: &Response) -> Value {
    serde_json::from_slice(&resp.body).expect("valid JSON response")
}

#[test]
fn auth_header_and_query_extraction() {
    let mut req = anon_req("GET", "/Moonfin/Ping");
    req.headers
        .push(("X-Emby-Token".to_owned(), "tok-emby".to_owned()));
    assert_eq!(extract_token(&req).as_deref(), Some("tok-emby"));

    let mut req2 = anon_req("GET", "/Moonfin/Ping");
    req2.headers.push((
        "Authorization".to_owned(),
        r#"MediaBrowser Client="Moonfin", Device="iPhone", Token="tok-mb""#.to_owned(),
    ));
    assert_eq!(extract_token(&req2).as_deref(), Some("tok-mb"));

    let mut req3 = anon_req("GET", "/Moonfin/Ping");
    req3.query = "foo=bar&api_key=tok-qs".to_owned();
    assert_eq!(extract_token(&req3).as_deref(), Some("tok-qs"));
}

#[test]
fn unauthenticated_rejected_and_token_fallback_cached() {
    let kv = MemKv::new(1000);
    let store = Store::new(&kv);
    let mut cfg = PluginConfig::default();
    cfg.ferrofin_local_url = "http://127.0.0.1:8096".to_owned();

    let http = MockHttp::new(|_m, url, _h, _b| {
        assert_eq!(url, "http://127.0.0.1:8096/Users/Me");
        HttpReply {
            status: 200,
            headers: vec![],
            body: br#"{"Id":"u-42","Policy":{"IsAdministrator":true}}"#.to_vec(),
        }
    });

    // Missing auth -> 401
    let resp = route_request(&anon_req("GET", "/Moonfin/Ping"), &cfg, &store, &http);
    assert_eq!(resp.status, 401);

    // Token auth -> resolves via /Users/Me and caches
    let mut req = anon_req("GET", "/Moonfin/Whoami");
    req.headers
        .push(("X-MediaBrowser-Token".to_owned(), "secret-tok".to_owned()));
    let resp1 = route_request(&req, &cfg, &store, &http);
    assert_eq!(resp1.status, 200);
    assert_eq!(json_body(&resp1)["userId"], "u-42");
    assert_eq!(json_body(&resp1)["admin"], true);
    assert_eq!(http.call_count(), 1);

    // Second call uses KV cache
    let resp2 = route_request(&req, &cfg, &store, &http);
    assert_eq!(resp2.status, 200);
    assert_eq!(http.call_count(), 1);
}

#[test]
fn ping_and_router_path_normalization() {
    let kv = MemKv::new(1000);
    let store = Store::new(&kv);
    let http = MockHttp::new(|_, _, _, _| unreachable!());

    let mut cfg = PluginConfig::default();
    cfg.enable_seerr = true;
    cfg.seerr_url = "https://seerr.example.com/".to_owned();
    cfg.seerr_api_key = "super-secret".to_owned();
    cfg.tmdb_api_key = "tmdb-key".to_owned();
    cfg.default_user_settings
        .insert("theme".to_owned(), json!("midnight"));

    for path in ["/Moonfin/Ping", "/moonfin/ping/", "/Ping"] {
        let resp = route_request(&authed_req("GET", path, "u1", false), &cfg, &store, &http);
        assert_eq!(resp.status, 200);
        let body = json_body(&resp);
        assert_eq!(body["installed"], true);
        assert_eq!(body["settingsSyncEnabled"], true);
        assert_eq!(body["seerrEnabled"], true);
        assert_eq!(body["seerrUrl"], "https://seerr.example.com");
        assert_eq!(body["tmdbAvailable"], true);
        assert_eq!(body["mdblistAvailable"], false);
        assert_eq!(body["pinSupported"], true);
        assert_eq!(body["messagesSupported"], true);
        assert_eq!(body["defaultSettings"]["theme"], "midnight");
    }

    let not_found = route_request(
        &authed_req("GET", "/Moonfin/DoesNotExist", "u1", false),
        &cfg,
        &store,
        &http,
    );
    assert_eq!(not_found.status, 404);
}

#[test]
fn multi_profile_settings_isolation_and_resolution() {
    let kv = MemKv::new(2000);
    let store = Store::new(&kv);
    let http = MockHttp::new(|_, _, _, _| unreachable!());

    let mut cfg = PluginConfig::default();
    cfg.default_user_settings
        .insert("accentColor".to_owned(), json!("blue"));
    cfg.default_user_settings
        .insert("showClock".to_owned(), json!(true));

    // User 1 saves global and mobile profiles
    let mut post_global = authed_req("POST", "/Moonfin/Settings/Profile/global", "u1", false);
    post_global.body = Some(
        br#"{"profile":{"accentColor":"purple","DetailsScreenBlur":"12"},"clientId":"ios-1"}"#
            .to_vec(),
    );
    let r1 = route_request(&post_global, &cfg, &store, &http);
    assert_eq!(r1.status, 200);
    assert_eq!(json_body(&r1)["Success"], true);

    let mut post_mobile = authed_req("POST", "/Moonfin/Settings/Profile/mobile", "u1", false);
    post_mobile.body = Some(br#"{"profile":{"accentColor":"emerald"}}"#.to_vec());
    let r2 = route_request(&post_mobile, &cfg, &store, &http);
    assert_eq!(r2.status, 200);

    // Resolved mobile layers: mobile -> global -> admin defaults
    let res_mobile = route_request(
        &authed_req("GET", "/Moonfin/Settings/Resolved/mobile", "u1", false),
        &cfg,
        &store,
        &http,
    );
    assert_eq!(res_mobile.status, 200);
    let b = json_body(&res_mobile);
    assert_eq!(b["accentColor"], "emerald");
    assert_eq!(b["detailsScreenBlur"], "12");
    assert_eq!(b["showClock"], true);

    // User 2 is isolated from User 1
    let u2_get = route_request(
        &authed_req("GET", "/Moonfin/Settings", "u2", false),
        &cfg,
        &store,
        &http,
    );
    assert_eq!(u2_get.status, 404);

    // Stream endpoint returns 501 cleanly
    let stream = route_request(
        &authed_req("GET", "/Moonfin/Settings/Stream", "u1", false),
        &cfg,
        &store,
        &http,
    );
    assert_eq!(stream.status, 501);
    assert_eq!(json_body(&stream)["supported"], false);

    // Cannot delete global profile directly
    let del_global = route_request(
        &authed_req("DELETE", "/Moonfin/Settings/Profile/global", "u1", false),
        &cfg,
        &store,
        &http,
    );
    assert_eq!(del_global.status, 400);
}

#[test]
fn salted_pin_hashing_verification_and_lockout() {
    let kv = MemKv::new(5000);
    let store = Store::new(&kv);
    let http = MockHttp::new(|_, _, _, _| unreachable!());
    let cfg = PluginConfig::default();

    // Status before setting
    let st0 = route_request(
        &authed_req("GET", "/Moonfin/Pin", "u1", false),
        &cfg,
        &store,
        &http,
    );
    assert_eq!(json_body(&st0)["enabled"], false);

    // Invalid PIN shape rejected
    let mut bad_set = authed_req("PUT", "/Moonfin/Pin", "u1", false);
    bad_set.body = Some(br#"{"pin":"abcd"}"#.to_vec());
    assert_eq!(route_request(&bad_set, &cfg, &store, &http).status, 400);

    // Valid PIN set
    let mut set_req = authed_req("PUT", "/Moonfin/Pin", "u1", false);
    set_req.body = Some(br#"{"pin":"1357"}"#.to_vec());
    assert_eq!(route_request(&set_req, &cfg, &store, &http).status, 200);

    // Stored hash is salted, not plaintext
    let raw_stored = String::from_utf8(kv.get_raw("user:u1:pin").unwrap()).unwrap();
    assert!(!raw_stored.contains("1357"));
    assert!(raw_stored.contains(':'));

    // Verify right PIN
    let mut verify_ok = authed_req("POST", "/Moonfin/Pin/Verify", "u1", false);
    verify_ok.body = Some(br#"{"pin":"1357"}"#.to_vec());
    let r_ok = route_request(&verify_ok, &cfg, &store, &http);
    assert_eq!(r_ok.status, 200);
    assert_eq!(json_body(&r_ok)["valid"], true);

    // 5 wrong attempts allowed, 6th locks out with 429
    let mut verify_bad = authed_req("POST", "/Moonfin/Pin/Verify", "u1", false);
    verify_bad.body = Some(br#"{"pin":"0000"}"#.to_vec());
    for _ in 0..5 {
        let r = route_request(&verify_bad, &cfg, &store, &http);
        assert_eq!(r.status, 200);
        assert_eq!(json_body(&r)["valid"], false);
    }
    let locked = route_request(&verify_bad, &cfg, &store, &http);
    assert_eq!(locked.status, 429);
    assert!(json_body(&locked)["retryAfterSeconds"].as_u64().unwrap() > 0);
}

#[test]
fn ttl_cache_and_metadata_proxy() {
    let kv = MemKv::new(10_000);
    let store = Store::new(&kv);
    let mut cfg = PluginConfig::default();
    cfg.mdblist_api_key = "mdb-secret".to_owned();

    let http = MockHttp::new(|_m, url, _h, _b| {
        assert!(url.contains("api.mdblist.com/tmdb/movie/550/"));
        HttpReply {
            status: 200,
            headers: vec![],
            body: br#"{"ratings":[{"source":"imdb","value":8.8,"score":88,"votes":2000000}]}"#
                .to_vec(),
        }
    });

    let mut req = authed_req("GET", "/Moonfin/MdbList/Ratings", "u1", false);
    req.query = "type=movie&tmdbId=550".to_owned();

    let r1 = route_request(&req, &cfg, &store, &http);
    assert_eq!(r1.status, 200);
    assert_eq!(json_body(&r1)["success"], true);
    assert_eq!(json_body(&r1)["ratings"][0]["source"], "imdb");
    assert_eq!(http.call_count(), 1);

    // Cache hit before TTL
    kv.advance(3600);
    let r2 = route_request(&req, &cfg, &store, &http);
    assert_eq!(r2.status, 200);
    assert_eq!(http.call_count(), 1);

    // Cache expired after 24h
    kv.advance(24 * 3600);
    let r3 = route_request(&req, &cfg, &store, &http);
    assert_eq!(r3.status, 200);
    assert_eq!(http.call_count(), 2);
}

#[test]
fn seerr_proxy_injects_api_key_and_blocks_traversal() {
    let kv = MemKv::new(1000);
    let store = Store::new(&kv);
    let mut cfg = PluginConfig::default();
    cfg.enable_seerr = true;
    cfg.seerr_url = "https://seerr.local".to_owned();
    cfg.seerr_api_key = "admin-seerr-secret".to_owned();

    let http = MockHttp::new(|method, url, headers, _body| {
        assert_eq!(method, "GET");
        assert_eq!(url, "https://seerr.local/api/v1/request?take=10");
        assert!(headers
            .iter()
            .any(|(k, v)| k == "X-Api-Key" && v == "admin-seerr-secret"));
        HttpReply {
            status: 200,
            headers: vec![
                ("content-type".to_owned(), "application/json".to_owned()),
                ("set-cookie".to_owned(), "connect.sid=secret".to_owned()),
            ],
            body: br#"{"results":[]}"#.to_vec(),
        }
    });

    // Config endpoint never leaks API key
    let cfg_resp = route_request(
        &authed_req("GET", "/Moonfin/Seerr/Config", "u1", false),
        &cfg,
        &store,
        &http,
    );
    assert_eq!(cfg_resp.status, 200);
    assert!(!String::from_utf8_lossy(&cfg_resp.body).contains("admin-seerr-secret"));

    // Proxy forwards and strips set-cookie
    let mut proxy_req = authed_req("GET", "/Moonfin/Seerr/Api/request", "u1", false);
    proxy_req.query = "take=10".to_owned();
    let proxy_resp = route_request(&proxy_req, &cfg, &store, &http);
    assert_eq!(proxy_resp.status, 200);
    assert!(!proxy_resp
        .headers
        .iter()
        .any(|(k, _)| k.eq_ignore_ascii_case("set-cookie")));

    // Path traversal blocked
    let bad_req = authed_req("GET", "/Moonfin/Seerr/Api/%2e%2e/admin", "u1", false);
    assert_eq!(route_request(&bad_req, &cfg, &store, &http).status, 400);
}

#[test]
fn server_messages_broadcast_and_audience() {
    let kv = MemKv::new(1000);
    let store = Store::new(&kv);
    let http = MockHttp::new(|_, _, _, _| unreachable!());
    let mut cfg = PluginConfig::default();
    cfg.broadcast_message = Some(BroadcastConfig {
        enabled: true,
        id: "maint-1".to_owned(),
        title: "Maintenance".to_owned(),
        body: "Server restarting at midnight".to_owned(),
        color: "yellow".to_owned(),
        delivery: "popup".to_owned(),
        action_label: None,
        action_url: None,
        audience: "all".to_owned(),
    });

    let resp = route_request(
        &authed_req("GET", "/Moonfin/Messages", "u1", false),
        &cfg,
        &store,
        &http,
    );
    assert_eq!(resp.status, 200);
    let body = json_body(&resp);
    assert_eq!(body["items"].as_array().unwrap().len(), 1);
    assert_eq!(body["items"][0]["Id"], "maint-1");
    assert_eq!(body["items"][0]["Title"], "Maintenance");
    assert_eq!(body["items"][0]["Delivery"], "popup");
}

#[test]
fn holyarrs_config_status_and_auth_handshake() {
    let kv = MemKv::new(1000);
    let store = Store::new(&kv);
    let http = MockHttp::new(|_, _, _, _| unreachable!());

    let mut cfg = PluginConfig::default();
    cfg.enable_seerr = true;
    cfg.request_provider = "holyarrs".to_owned();
    cfg.holyarrs_url = "https://arrs.ivy/".to_owned();
    cfg.holyarrs_radarr_key = "radarr-secret".to_owned();
    cfg.holyarrs_sonarr_key = "sonarr-secret".to_owned();
    cfg.tmdb_api_key = "tmdb-key".to_owned();

    // Ping & Seerr/Config point seerrUrl to Ferrofin plugin route prefix
    let ping = route_request(
        &authed_req("GET", "/Moonfin/Ping", "u1", false),
        &cfg,
        &store,
        &http,
    );
    assert_eq!(ping.status, 200);
    let ping_body = json_body(&ping);
    assert_eq!(ping_body["seerrEnabled"], true);
    assert_eq!(
        ping_body["seerrUrl"],
        "/Plugins/8f4e2a91-6c3d-4b7e-9a12-5d8f3e1b7c04/web/Moonfin/Seerr"
    );

    let sc = route_request(
        &authed_req("GET", "/Moonfin/Seerr/Config", "u1", false),
        &cfg,
        &store,
        &http,
    );
    assert_eq!(
        json_body(&sc)["url"],
        "/Plugins/8f4e2a91-6c3d-4b7e-9a12-5d8f3e1b7c04/web/Moonfin/Seerr"
    );

    // Status & auth handshake
    let st = route_request(
        &authed_req("GET", "/Moonfin/Seerr/Api/status", "u1", false),
        &cfg,
        &store,
        &http,
    );
    assert_eq!(st.status, 200);
    assert_eq!(json_body(&st)["updateAvailable"], false);

    let me = route_request(
        &authed_req("GET", "/api/v1/auth/me", "u1", false),
        &cfg,
        &store,
        &http,
    );
    assert_eq!(me.status, 200);
    assert_eq!(json_body(&me)["id"], 1);
    assert_eq!(json_body(&me)["displayName"], "u1");
}

#[test]
fn holyarrs_discover_and_details_merge_library_status() {
    let kv = MemKv::new(1000);
    let store = Store::new(&kv);
    let mut cfg = PluginConfig::default();
    cfg.enable_seerr = true;
    cfg.request_provider = "holyarrs".to_owned();
    cfg.holyarrs_url = "http://localhost:6262".to_owned();
    cfg.holyarrs_radarr_key = "rad-key".to_owned();
    cfg.holyarrs_sonarr_key = "son-key".to_owned();
    cfg.tmdb_api_key = "tmdb-key".to_owned();

    let http = MockHttp::new(|_method, url, headers, _body| {
        if url.starts_with("https://api.themoviedb.org/3/discover/movie") {
            HttpReply {
                status: 200,
                headers: vec![],
                body: br#"{"page":1,"total_pages":5,"total_results":100,"results":[{"id":550,"title":"Fight Club","poster_path":"/p.jpg","overview":"Rule 1","release_date":"1999-10-15"},{"id":603,"title":"The Matrix","poster_path":"/m.jpg","overview":"Neo","release_date":"1999-03-31"}]}"#.to_vec(),
            }
        } else if url.starts_with("https://api.themoviedb.org/3/tv/1399") {
            HttpReply {
                status: 200,
                headers: vec![],
                body: br#"{"id":1399,"name":"Game of Thrones","overview":"Winter","seasons":[{"id":1,"season_number":1,"name":"Season 1","episode_count":10}]}"#.to_vec(),
            }
        } else if url == "http://localhost:6262/radarr/api/v3/movie" {
            assert!(headers
                .iter()
                .any(|(k, v)| k == "X-Api-Key" && v == "rad-key"));
            HttpReply {
                status: 200,
                headers: vec![],
                body: br#"[{"tmdbId":550,"hasFile":true}]"#.to_vec(),
            }
        } else if url == "http://localhost:6262/sonarr/api/v3/series" {
            assert!(headers
                .iter()
                .any(|(k, v)| k == "X-Api-Key" && v == "son-key"));
            HttpReply {
                status: 200,
                headers: vec![],
                body: br#"[{"tmdbId":1399,"statistics":{"episodeFileCount":10},"seasons":[{"seasonNumber":1,"monitored":true,"statistics":{"episodeFileCount":10}}]}]"#.to_vec(),
            }
        } else {
            panic!("unexpected URL: {url}");
        }
    });

    let mut disc = authed_req("GET", "/Moonfin/Seerr/Api/discover/movies", "u1", false);
    disc.query = "page=1".to_owned();
    let r1 = route_request(&disc, &cfg, &store, &http);
    assert_eq!(r1.status, 200);
    let b1 = json_body(&r1);
    assert_eq!(b1["totalPages"], 5);
    assert_eq!(b1["results"][0]["id"], 550);
    assert_eq!(b1["results"][0]["mediaType"], "movie");
    assert_eq!(b1["results"][0]["mediaInfo"]["status"], 5); // Available
    assert_eq!(b1["results"][1]["id"], 603);
    assert_eq!(b1["results"][1]["mediaInfo"]["status"], 1); // Unknown

    let tv_det = route_request(
        &authed_req("GET", "/Moonfin/Seerr/Api/tv/1399", "u1", false),
        &cfg,
        &store,
        &http,
    );
    assert_eq!(tv_det.status, 200);
    let b2 = json_body(&tv_det);
    assert_eq!(b2["name"], "Game of Thrones");
    assert_eq!(b2["mediaInfo"]["status"], 5);
    assert_eq!(b2["mediaInfo"]["seasons"][0]["seasonNumber"], 1);
    assert_eq!(b2["mediaInfo"]["seasons"][0]["status"], 5);
}

#[test]
fn holyarrs_create_movie_and_tv_requests() {
    let kv = MemKv::new(1000);
    let store = Store::new(&kv);
    let mut cfg = PluginConfig::default();
    cfg.enable_seerr = true;
    cfg.request_provider = "holyarrs".to_owned();
    cfg.holyarrs_url = "http://localhost:6262".to_owned();
    cfg.holyarrs_radarr_key = "rad-key".to_owned();
    cfg.holyarrs_sonarr_key = "son-key".to_owned();

    let http = MockHttp::new(|method, url, _headers, body| {
        match (method, url) {
            ("GET", "http://localhost:6262/radarr/api/v3/movie/lookup/tmdb?tmdbId=550") => {
                HttpReply {
                    status: 200,
                    headers: vec![],
                    body: br#"{"title":"Fight Club","tmdbId":550}"#.to_vec(),
                }
            }
            ("GET", "http://localhost:6262/radarr/api/v3/qualityprofile") => HttpReply {
                status: 200,
                headers: vec![],
                body: br#"[{"id":4,"name":"HD-1080p"}]"#.to_vec(),
            },
            ("GET", "http://localhost:6262/radarr/api/v3/rootfolder") => HttpReply {
                status: 200,
                headers: vec![],
                body: br#"[{"path":"/movies"}]"#.to_vec(),
            },
            ("POST", "http://localhost:6262/radarr/api/v3/movie") => {
                let v: Value = serde_json::from_slice(body.unwrap()).unwrap();
                assert_eq!(v["qualityProfileId"], 4);
                assert_eq!(v["rootFolderPath"], "/movies");
                assert_eq!(v["monitored"], true);
                assert_eq!(v["addOptions"]["searchForMovie"], true);
                HttpReply {
                    status: 201,
                    headers: vec![],
                    body: br#"{"id":10}"#.to_vec(),
                }
            }
            ("GET", "http://localhost:6262/sonarr/api/v3/series/lookup?term=tmdb:1399") => {
                HttpReply {
                    status: 200,
                    headers: vec![],
                    body: br#"[{"title":"Game of Thrones","tvdbId":121361,"seasons":[{"seasonNumber":0,"monitored":false},{"seasonNumber":1,"monitored":false},{"seasonNumber":2,"monitored":false}]}]"#.to_vec(),
                }
            }
            ("GET", "http://localhost:6262/sonarr/api/v3/qualityprofile") => HttpReply {
                status: 200,
                headers: vec![],
                body: br#"[{"id":7,"name":"Any"}]"#.to_vec(),
            },
            ("GET", "http://localhost:6262/sonarr/api/v3/rootfolder") => HttpReply {
                status: 200,
                headers: vec![],
                body: br#"[{"path":"/tv"}]"#.to_vec(),
            },
            ("POST", "http://localhost:6262/sonarr/api/v3/series") => {
                let v: Value = serde_json::from_slice(body.unwrap()).unwrap();
                assert_eq!(v["qualityProfileId"], 7);
                assert_eq!(v["rootFolderPath"], "/tv");
                assert_eq!(v["seasons"][1]["monitored"], true);
                assert_eq!(v["seasons"][2]["monitored"], false);
                assert_eq!(v["addOptions"]["searchForMissingEpisodes"], true);
                HttpReply {
                    status: 201,
                    headers: vec![],
                    body: br#"{"id":20}"#.to_vec(),
                }
            }
            _ => panic!("unexpected call: {method} {url}"),
        }
    });

    let mut req_movie = authed_req("POST", "/Moonfin/Seerr/Api/request", "u1", false);
    req_movie.body = Some(br#"{"mediaType":"movie","mediaId":550}"#.to_vec());
    let rm = route_request(&req_movie, &cfg, &store, &http);
    assert_eq!(rm.status, 201);
    assert_eq!(json_body(&rm)["status"], 2);
    assert_eq!(json_body(&rm)["media"]["status"], 3);

    let mut req_tv = authed_req("POST", "/api/v1/request", "u1", false);
    req_tv.body = Some(br#"{"mediaType":"tv","mediaId":1399,"seasons":[1]}"#.to_vec());
    let rt = route_request(&req_tv, &cfg, &store, &http);
    assert_eq!(rt.status, 201);
    assert_eq!(json_body(&rt)["status"], 2);
    assert_eq!(json_body(&rt)["media"]["tmdbId"], 1399);
}

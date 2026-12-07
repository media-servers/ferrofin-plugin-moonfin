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


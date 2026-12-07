use serde_json::json;
use sha2::{Digest, Sha256};

use crate::models::{CallerIdentity, PinRecord, PinRequest, PluginConfig, Request, Response};
use crate::store::{KvBackend, Store};

const PIN_LENGTH: usize = 4;
const PIN_FREE_ATTEMPTS: u32 = 5;
const PIN_LOCKOUT_STEP_SECS: u64 = 30;
const PIN_MAX_LOCKOUT_SECS: u64 = 900;

fn pin_key(user_id: &str) -> String {
    format!("user:{user_id}:pin")
}

fn check_pin_enabled(cfg: &PluginConfig) -> Option<Response> {
    if !cfg.enable_pin_protection {
        Some(Response::error(404, "PIN protection is disabled"))
    } else {
        None
    }
}

pub fn is_valid_pin_shape(pin: &str) -> bool {
    pin.len() == PIN_LENGTH && pin.bytes().all(|b| b.is_ascii_digit())
}

pub fn hash_pin_with_salt(pin: &str, salt_hex: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(salt_hex.as_bytes());
    hasher.update(b":");
    hasher.update(pin.as_bytes());
    let digest = hex::encode(hasher.finalize());
    format!("{salt_hex}:{digest}")
}

pub fn verify_pin_hash(pin: &str, stored: &str) -> bool {
    let Some((salt_hex, expected_hex)) = stored.split_once(':') else {
        return false;
    };
    if salt_hex.is_empty() || expected_hex.is_empty() {
        return false;
    }
    let computed = hash_pin_with_salt(pin, salt_hex);
    let Some((_, computed_hex)) = computed.split_once(':') else {
        return false;
    };
    constant_time_eq(computed_hex.as_bytes(), expected_hex.as_bytes())
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn generate_salt_hex(user_id: &str, now_secs: u64, counter: u32) -> String {
    let seed = format!("moonfin-pin-salt:{user_id}:{now_secs}:{counter}");
    let digest = Sha256::digest(seed.as_bytes());
    hex::encode(&digest[..16])
}

fn lockout_seconds(failed: u32) -> u64 {
    if failed <= PIN_FREE_ATTEMPTS {
        return 0;
    }
    let extra = (failed - PIN_FREE_ATTEMPTS) as u64;
    (extra.saturating_mul(PIN_LOCKOUT_STEP_SECS)).min(PIN_MAX_LOCKOUT_SECS)
}

enum PinCheckResult {
    Valid,
    Wrong,
    Locked(u64),
    NoneSet,
}

fn check_and_update_pin<S: KvBackend>(
    store: &Store<S>,
    user_id: &str,
    guess: &str,
) -> Result<PinCheckResult, String> {
    let key = pin_key(user_id);
    let Some(mut rec) = store.get_json::<PinRecord>(&key)? else {
        return Ok(PinCheckResult::NoneSet);
    };
    let now = store.now_secs();
    if let Some(until) = rec.locked_until_epoch {
        if until > now {
            return Ok(PinCheckResult::Locked(until - now));
        }
    }

    if is_valid_pin_shape(guess) && verify_pin_hash(guess, &rec.hash) {
        if rec.failed > 0 || rec.locked_until_epoch.is_some() {
            rec.failed = 0;
            rec.locked_until_epoch = None;
            store.set_json(&key, &rec)?;
        }
        return Ok(PinCheckResult::Valid);
    }

    rec.failed = rec.failed.saturating_add(1);
    let wait = lockout_seconds(rec.failed);
    if wait > 0 {
        rec.locked_until_epoch = Some(now.saturating_add(wait));
        store.set_json(&key, &rec)?;
        Ok(PinCheckResult::Locked(wait))
    } else {
        rec.locked_until_epoch = None;
        store.set_json(&key, &rec)?;
        Ok(PinCheckResult::Wrong)
    }
}

pub fn handle_pin_status<S: KvBackend>(
    caller: &CallerIdentity,
    cfg: &PluginConfig,
    store: &Store<S>,
) -> Response {
    if let Some(resp) = check_pin_enabled(cfg) {
        return resp;
    }
    let enabled = match store.get_json::<PinRecord>(&pin_key(&caller.user_id)) {
        Ok(Some(rec)) => !rec.hash.is_empty(),
        Ok(None) => false,
        Err(e) => return Response::error(500, format!("Failed to read PIN: {e}")),
    };
    Response::json(200, &json!({ "enabled": enabled }))
}

pub fn handle_set_pin<S: KvBackend>(
    req: &Request,
    caller: &CallerIdentity,
    cfg: &PluginConfig,
    store: &Store<S>,
) -> Response {
    if let Some(resp) = check_pin_enabled(cfg) {
        return resp;
    }
    let body: PinRequest = req
        .body
        .as_deref()
        .and_then(|b| serde_json::from_slice(b).ok())
        .unwrap_or_default();

    if !is_valid_pin_shape(&body.pin) {
        return Response::error(400, "A PIN is exactly four digits");
    }

    match check_and_update_pin(store, &caller.user_id, &body.current_pin) {
        Ok(PinCheckResult::NoneSet | PinCheckResult::Valid) => {}
        Ok(PinCheckResult::Wrong) => {
            return Response::error(403, "The current PIN is wrong");
        }
        Ok(PinCheckResult::Locked(wait)) => return too_many_attempts(wait),
        Err(e) => return Response::error(500, format!("Failed to verify PIN: {e}")),
    }

    let now = store.now_secs();
    let salt = generate_salt_hex(&caller.user_id, now, 1);
    let rec = PinRecord {
        hash: hash_pin_with_salt(&body.pin, &salt),
        failed: 0,
        locked_until_epoch: None,
        updated_epoch: now,
    };
    if let Err(e) = store.set_json(&pin_key(&caller.user_id), &rec) {
        return Response::error(500, format!("Failed to save PIN: {e}"));
    }
    Response::json(200, &json!({ "enabled": true }))
}

pub fn handle_verify_pin<S: KvBackend>(
    req: &Request,
    caller: &CallerIdentity,
    cfg: &PluginConfig,
    store: &Store<S>,
) -> Response {
    if let Some(resp) = check_pin_enabled(cfg) {
        return resp;
    }
    let body: PinRequest = req
        .body
        .as_deref()
        .and_then(|b| serde_json::from_slice(b).ok())
        .unwrap_or_default();

    match check_and_update_pin(store, &caller.user_id, &body.pin) {
        Ok(PinCheckResult::NoneSet) => Response::error(404, "No PIN is set"),
        Ok(PinCheckResult::Locked(wait)) => too_many_attempts(wait),
        Ok(PinCheckResult::Valid) => Response::json(200, &json!({ "valid": true })),
        Ok(PinCheckResult::Wrong) => Response::json(200, &json!({ "valid": false })),
        Err(e) => Response::error(500, format!("Failed to verify PIN: {e}")),
    }
}

pub fn handle_remove_pin<S: KvBackend>(
    req: &Request,
    caller: &CallerIdentity,
    cfg: &PluginConfig,
    store: &Store<S>,
) -> Response {
    if let Some(resp) = check_pin_enabled(cfg) {
        return resp;
    }
    let body: PinRequest = req
        .body
        .as_deref()
        .and_then(|b| serde_json::from_slice(b).ok())
        .unwrap_or_default();
    let current = if body.current_pin.is_empty() {
        &body.pin
    } else {
        &body.current_pin
    };

    match check_and_update_pin(store, &caller.user_id, current) {
        Ok(PinCheckResult::NoneSet | PinCheckResult::Valid) => {}
        Ok(PinCheckResult::Wrong) => {
            return Response::error(403, "The current PIN is wrong");
        }
        Ok(PinCheckResult::Locked(wait)) => return too_many_attempts(wait),
        Err(e) => return Response::error(500, format!("Failed to verify PIN: {e}")),
    }

    if let Err(e) = store.delete(&pin_key(&caller.user_id)) {
        return Response::error(500, format!("Failed to remove PIN: {e}"));
    }
    Response::json(200, &json!({ "enabled": false }))
}

pub fn handle_admin_set_pin<S: KvBackend>(
    req: &Request,
    target_user_id: &str,
    caller: &CallerIdentity,
    cfg: &PluginConfig,
    store: &Store<S>,
) -> Response {
    if let Some(resp) = check_pin_enabled(cfg) {
        return resp;
    }
    if !caller.is_admin {
        return Response::error(403, "Administrator privileges required");
    }
    let body: PinRequest = req
        .body
        .as_deref()
        .and_then(|b| serde_json::from_slice(b).ok())
        .unwrap_or_default();
    if !is_valid_pin_shape(&body.pin) {
        return Response::error(400, "A PIN is exactly four digits");
    }
    let now = store.now_secs();
    let salt = generate_salt_hex(target_user_id, now, 2);
    let rec = PinRecord {
        hash: hash_pin_with_salt(&body.pin, &salt),
        failed: 0,
        locked_until_epoch: None,
        updated_epoch: now,
    };
    if let Err(e) = store.set_json(&pin_key(target_user_id), &rec) {
        return Response::error(500, format!("Failed to save PIN: {e}"));
    }
    Response::json(200, &json!({ "enabled": true }))
}

pub fn handle_admin_remove_pin<S: KvBackend>(
    target_user_id: &str,
    caller: &CallerIdentity,
    cfg: &PluginConfig,
    store: &Store<S>,
) -> Response {
    if let Some(resp) = check_pin_enabled(cfg) {
        return resp;
    }
    if !caller.is_admin {
        return Response::error(403, "Administrator privileges required");
    }
    if let Err(e) = store.delete(&pin_key(target_user_id)) {
        return Response::error(500, format!("Failed to remove PIN: {e}"));
    }
    Response::json(200, &json!({ "enabled": false }))
}

fn too_many_attempts(wait_secs: u64) -> Response {
    let mut resp = Response::json(
        429,
        &json!({
            "error": "Too many attempts",
            "retryAfterSeconds": wait_secs,
        }),
    );
    resp.headers
        .push(("retry-after".to_owned(), wait_secs.to_string()));
    resp
}


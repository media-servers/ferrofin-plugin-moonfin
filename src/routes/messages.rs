use serde_json::json;
use sha2::{Digest, Sha256};

use crate::models::{CallerIdentity, PluginConfig, Request, Response, ServerMessage};
use crate::store::{KvBackend, Store};

const KEY_MESSAGES: &str = "messages";
const MAX_MESSAGES: usize = 50;
const MAX_TITLE_LEN: usize = 120;
const MAX_BODY_LEN: usize = 2000;

pub fn handle_get_messages<S: KvBackend>(
    caller: &CallerIdentity,
    cfg: &PluginConfig,
    store: &Store<S>,
) -> Response {
    if !cfg.enable_server_messages {
        return Response::json(200, &json!({ "items": [] }));
    }

    let mut items: Vec<ServerMessage> = store
        .get_json(KEY_MESSAGES)
        .ok()
        .flatten()
        .unwrap_or_default();

    // Include admin-configured broadcast message from PluginConfig if enabled.
    if let Some(bc) = &cfg.broadcast_message {
        if bc.enabled && (!bc.title.trim().is_empty() || !bc.body.trim().is_empty()) {
            let msg = ServerMessage {
                id: if bc.id.trim().is_empty() {
                    "config-broadcast".to_owned()
                } else {
                    bc.id.trim().to_owned()
                },
                title: truncate_chars(bc.title.trim(), MAX_TITLE_LEN),
                body: truncate_chars(bc.body.trim(), MAX_BODY_LEN),
                color: sanitize_color(&bc.color),
                delivery: sanitize_delivery(&bc.delivery),
                action_label: bc.action_label.clone().filter(|s| !s.trim().is_empty()),
                action_url: bc.action_url.clone().filter(|s| !s.trim().is_empty()),
                start_utc: None,
                end_utc: None,
                audience: sanitize_audience(&bc.audience),
                target_user_ids: Vec::new(),
                created_utc: "1970-01-01T00:00:00Z".to_owned(),
                created_by_user_id: None,
            };
            items.insert(0, msg);
        }
    }

    let visible: Vec<ServerMessage> = items
        .into_iter()
        .filter(|m| is_visible_to(m, caller))
        .collect();

    Response::json(200, &json!({ "items": visible }))
}

pub fn handle_admin_get_messages<S: KvBackend>(
    caller: &CallerIdentity,
    store: &Store<S>,
) -> Response {
    if !caller.is_admin {
        return Response::error(403, "Administrator privileges required");
    }
    let items: Vec<ServerMessage> = store
        .get_json(KEY_MESSAGES)
        .ok()
        .flatten()
        .unwrap_or_default();
    Response::json(200, &json!({ "items": items }))
}

pub fn handle_admin_post_message<S: KvBackend>(
    req: &Request,
    caller: &CallerIdentity,
    store: &Store<S>,
) -> Response {
    if !caller.is_admin {
        return Response::error(403, "Administrator privileges required");
    }
    let Some(body) = req.body.as_deref() else {
        return Response::error(400, "A message body is required");
    };
    let Ok(mut msg) = serde_json::from_slice::<ServerMessage>(body) else {
        return Response::error(400, "Invalid message JSON");
    };

    msg.title = truncate_chars(msg.title.trim(), MAX_TITLE_LEN);
    msg.body = truncate_chars(msg.body.trim(), MAX_BODY_LEN);
    if msg.title.is_empty() && msg.body.is_empty() {
        return Response::error(400, "A message needs a title or a body");
    }
    msg.color = sanitize_color(&msg.color);
    msg.delivery = sanitize_delivery(&msg.delivery);
    msg.audience = sanitize_audience(&msg.audience);

    let mut list: Vec<ServerMessage> = store
        .get_json(KEY_MESSAGES)
        .ok()
        .flatten()
        .unwrap_or_default();

    if !msg.id.is_empty() {
        if let Some(existing) = list.iter_mut().find(|m| m.id.eq_ignore_ascii_case(&msg.id)) {
            msg.created_utc = existing.created_utc.clone();
            msg.created_by_user_id = existing.created_by_user_id.clone();
            *existing = msg.clone();
        } else {
            msg.created_utc = format!("{}", store.now_secs());
            msg.created_by_user_id = Some(caller.user_id.clone());
            list.insert(0, msg.clone());
        }
    } else {
        let seed = format!("{}:{}:{}", caller.user_id, store.now_secs(), list.len());
        msg.id = hex::encode(&Sha256::digest(seed.as_bytes())[..16]);
        msg.created_utc = format!("{}", store.now_secs());
        msg.created_by_user_id = Some(caller.user_id.clone());
        list.insert(0, msg.clone());
    }

    if list.len() > MAX_MESSAGES {
        list.truncate(MAX_MESSAGES);
    }

    if let Err(e) = store.set_json(KEY_MESSAGES, &list) {
        return Response::error(500, format!("Failed to save messages: {e}"));
    }
    Response::json(200, &json!({ "item": msg, "items": list }))
}

pub fn handle_admin_delete_message<S: KvBackend>(
    message_id: &str,
    caller: &CallerIdentity,
    store: &Store<S>,
) -> Response {
    if !caller.is_admin {
        return Response::error(403, "Administrator privileges required");
    }
    let mut list: Vec<ServerMessage> = store
        .get_json(KEY_MESSAGES)
        .ok()
        .flatten()
        .unwrap_or_default();
    let before = list.len();
    list.retain(|m| !m.id.eq_ignore_ascii_case(message_id));
    if list.len() != before {
        if let Err(e) = store.set_json(KEY_MESSAGES, &list) {
            return Response::error(500, format!("Failed to delete message: {e}"));
        }
    }
    Response::json(200, &json!({ "success": true }))
}

fn is_visible_to(msg: &ServerMessage, caller: &CallerIdentity) -> bool {
    match msg.audience.as_str() {
        "admins" => caller.is_admin,
        "users" => msg
            .target_user_ids
            .iter()
            .any(|id| id.eq_ignore_ascii_case(&caller.user_id)),
        _ => true,
    }
}

fn sanitize_color(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "green" | "red" | "yellow" | "blue" => raw.trim().to_ascii_lowercase(),
        _ => "white".to_owned(),
    }
}

fn sanitize_delivery(raw: &str) -> String {
    if raw.trim().eq_ignore_ascii_case("popup") {
        "popup".to_owned()
    } else {
        "inbox".to_owned()
    }
}

fn sanitize_audience(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "admins" | "users" => raw.trim().to_ascii_lowercase(),
        _ => "all".to_owned(),
    }
}

fn truncate_chars(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}


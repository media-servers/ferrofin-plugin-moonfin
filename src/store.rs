#[cfg(target_arch = "wasm32")]
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Abstraction over Ferrofin's WIT `host::get_state` / `host::set_state` so
/// storage logic and TTL caching can be unit-tested in-memory.
pub trait KvBackend {
    fn get_raw(&self, key: &str) -> Option<Vec<u8>>;
    fn set_raw(&self, key: &str, value: Option<&[u8]>) -> Result<(), String>;
    fn now_secs(&self) -> u64;
}

/// Production backend backed by WIT host state & WASI wall clock.
#[cfg(target_arch = "wasm32")]
pub struct HostKvBackend;

#[cfg(target_arch = "wasm32")]
impl KvBackend for HostKvBackend {
    fn get_raw(&self, key: &str) -> Option<Vec<u8>> {
        crate::ferrofin::plugin::host::get_state(key)
    }

    fn set_raw(&self, key: &str, value: Option<&[u8]>) -> Result<(), String> {
        crate::ferrofin::plugin::host::set_state(key, value)
    }

    fn now_secs(&self) -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    }
}

#[derive(Serialize, Deserialize)]
struct CachedEnvelope<T> {
    expires_at: u64,
    value: T,
}

/// Typed JSON + TTL key-value store layered on `KvBackend`.
pub struct Store<'a, B: KvBackend> {
    backend: &'a B,
}

impl<'a, B: KvBackend> Store<'a, B> {
    pub fn new(backend: &'a B) -> Self {
        Self { backend }
    }

    pub fn now_secs(&self) -> u64 {
        self.backend.now_secs()
    }

    pub fn get_json<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>, String> {
        let safe_key = normalize_key(key);
        let Some(bytes) = self.backend.get_raw(&safe_key) else {
            return Ok(None);
        };
        if bytes.is_empty() {
            return Ok(None);
        }
        serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|e| format!("decode `{safe_key}`: {e}"))
    }

    pub fn set_json<T: Serialize>(&self, key: &str, value: &T) -> Result<(), String> {
        let safe_key = normalize_key(key);
        let bytes = serde_json::to_vec(value).map_err(|e| format!("encode `{safe_key}`: {e}"))?;
        self.backend.set_raw(&safe_key, Some(&bytes))
    }

    pub fn delete(&self, key: &str) -> Result<(), String> {
        let safe_key = normalize_key(key);
        self.backend.set_raw(&safe_key, None)
    }

    pub fn get_cached<T: DeserializeOwned>(&self, key: &str) -> Option<T> {
        let env: CachedEnvelope<T> = self.get_json(key).ok().flatten()?;
        if env.expires_at > self.now_secs() {
            Some(env.value)
        } else {
            let _ = self.delete(key);
            None
        }
    }

    pub fn set_cached<T: Serialize>(
        &self,
        key: &str,
        value: &T,
        ttl_secs: u64,
    ) -> Result<(), String> {
        let env = CachedEnvelope {
            expires_at: self.now_secs().saturating_add(ttl_secs),
            value,
        };
        self.set_json(key, &env)
    }
}

/// Ferrofin caps KV keys at 256 bytes and reserves `host:*`.
/// Any key longer than 200 bytes (or starting with `host:`) is hashed into `h:<sha256>`.
pub fn normalize_key(key: &str) -> String {
    if key.len() <= 200 && !key.starts_with("host:") {
        return key.to_owned();
    }
    let digest = Sha256::digest(key.as_bytes());
    format!("h:{}", hex::encode(digest))
}

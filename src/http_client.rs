use serde::de::DeserializeOwned;

/// Outbound HTTP response returned by `HttpBackend`.
#[derive(Debug, Clone)]
pub struct HttpReply {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl HttpReply {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// Abstraction over Ferrofin's WIT `host::http_fetch` for testability.
pub trait HttpBackend {
    fn fetch(
        &self,
        method: &str,
        url: &str,
        headers: &[(String, String)],
        body: Option<&[u8]>,
    ) -> Result<HttpReply, String>;
}

/// Production HTTP client backed by WIT `host::http_fetch`.
#[cfg(target_arch = "wasm32")]
pub struct HostHttpBackend;

#[cfg(target_arch = "wasm32")]
impl HttpBackend for HostHttpBackend {
    fn fetch(
        &self,
        method: &str,
        url: &str,
        headers: &[(String, String)],
        body: Option<&[u8]>,
    ) -> Result<HttpReply, String> {
        use crate::ferrofin::plugin::host;
        use crate::ferrofin::plugin::types::HttpRequest;

        let resp = host::http_fetch(&HttpRequest {
            method: method.to_owned(),
            url: url.to_owned(),
            headers: headers.to_vec(),
            body: body.map(|b| b.to_vec()),
        })?;

        Ok(HttpReply {
            status: resp.status,
            headers: resp.headers,
            body: resp.body,
        })
    }
}

pub fn get_json<H: HttpBackend, T: DeserializeOwned>(
    http: &H,
    url: &str,
    headers: &[(String, String)],
) -> Result<(u16, Option<T>), String> {
    let mut req_headers = vec![
        ("User-Agent".to_owned(), "Moonfin-Ferrofin/0.1".to_owned()),
        ("Accept".to_owned(), "application/json".to_owned()),
    ];
    req_headers.extend_from_slice(headers);

    let reply = http.fetch("GET", url, &req_headers, None)?;
    if !(200..300).contains(&reply.status) {
        return Ok((reply.status, None));
    }
    let parsed = serde_json::from_slice::<T>(&reply.body)
        .map_err(|e| format!("invalid JSON from upstream: {e}"))?;
    Ok((reply.status, Some(parsed)))
}


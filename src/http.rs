//! Optional blocking HTTP fetcher (feature `http`).
//!
//! Enable with:
//!
//! ```toml
//! rustplate = { version = "0.1", features = ["http"] }
//! ```
//!
//! Then:
//!
//! ```no_run
//! use std::sync::Arc;
//! use rustplate::{Fetcher, Renderer};
//!
//! let fetcher = Arc::new(rustplate::HttpFetcher::new().allow_host("api.example.com"));
//! let renderer = Renderer::builder().fetcher(fetcher).build();
//! ```

use crate::renderer::Fetcher;
use serde_json::Value;
use std::io::Read;
use std::time::Duration;

/// Blocking HTTP GET loader for `fetch(...)`.
///
/// The default has a 10-second timeout and a 2 MiB response limit. Use
/// [`HttpFetcher::allow_host`] to restrict which hosts templates may call.
pub struct HttpFetcher {
    agent: ureq::Agent,
    max_bytes: usize,
    allowed_hosts: Option<Vec<String>>,
}

impl Default for HttpFetcher {
    fn default() -> Self {
        Self::new()
    }
}

impl HttpFetcher {
    /// Create a fetcher with a 10-second timeout and a 2 MiB limit.
    pub fn new() -> Self {
        let agent = ureq::AgentBuilder::new()
            .timeout(Duration::from_secs(10))
            .build();
        Self {
            agent,
            max_bytes: 2 * 1024 * 1024,
            allowed_hosts: None,
        }
    }

    /// Set the maximum response body size.
    pub fn max_bytes(mut self, max_bytes: usize) -> Self {
        self.max_bytes = max_bytes;
        self
    }

    /// Allow only this host. Calling this repeatedly adds more hosts.
    ///
    /// When no host is allowed explicitly, every `http(s)` host is allowed.
    pub fn allow_host(mut self, host: impl Into<String>) -> Self {
        self.allowed_hosts
            .get_or_insert_with(Vec::new)
            .push(host.into());
        self
    }

    /// Allow several hosts at once.
    pub fn allow_hosts<I, S>(mut self, hosts: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let allowed = self.allowed_hosts.get_or_insert_with(Vec::new);
        allowed.extend(hosts.into_iter().map(Into::into));
        self
    }
}

impl Fetcher for HttpFetcher {
    fn fetch(&self, url: &str) -> Result<Value, String> {
        Ok(self.fetch_inner(url)?.0)
    }

    fn fetch_with_status(&self, url: &str) -> Result<(Value, u16), String> {
        self.fetch_inner(url)
    }
}

impl HttpFetcher {
    /// The one place that talks to the network: the parsed body together
    /// with the real HTTP status, so the response envelope can report it.
    fn fetch_inner(&self, url: &str) -> Result<(Value, u16), String> {
        if !url.starts_with("http://") && !url.starts_with("https://") {
            return Err("only http:// and https:// URLs are allowed".to_string());
        }

        if let Some(allowed_hosts) = &self.allowed_hosts {
            let host = host_of(url).ok_or_else(|| format!("invalid URL `{url}`"))?;
            if !allowed_hosts
                .iter()
                .any(|allowed| allowed.eq_ignore_ascii_case(host))
            {
                return Err(format!("host `{host}` is not in the allowlist"));
            }
        }

        let response = self.agent.get(url).call().map_err(|error| match error {
            ureq::Error::Status(code, _) => format!("HTTP {code}"),
            ureq::Error::Transport(error) => error.to_string(),
        })?;
        let status = response.status();

        if let Some(length) = response
            .header("content-length")
            .and_then(|value| value.parse::<usize>().ok())
        {
            if length > self.max_bytes {
                return Err(format!(
                    "response is too large ({} bytes, limit {})",
                    length, self.max_bytes
                ));
            }
        }

        let mut body = String::new();
        response
            .into_reader()
            .take(self.max_bytes as u64 + 1)
            .read_to_string(&mut body)
            .map_err(|error| error.to_string())?;

        if body.len() > self.max_bytes {
            return Err(format!(
                "response is too large (limit {} bytes)",
                self.max_bytes
            ));
        }

        let value = serde_json::from_str(&body)
            .map_err(|error| format!("response is not valid JSON: {error}"))?;
        Ok((value, status))
    }
}

fn host_of(url: &str) -> Option<&str> {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    let authority = authority.rsplit('@').next().unwrap_or(authority);

    if let Some(rest) = authority.strip_prefix('[') {
        return rest.split(']').next();
    }

    Some(authority.split(':').next().unwrap_or(authority))
}

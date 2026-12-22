//! HTTPS with JSON bodies: HTTPS only (but for a service on this computer, which is how the tests and a developer run
//! one), no cookies, no redirects. The same client Beholder's library uses, so the mod has one.
//!
//! Adapted from Overbright's `ob-infinity` (GPL-3.0-or-later).

use serde_json::Value;
use std::io::Read;
use std::time::Duration;

/// The most of an answer that is read.
const MAX_BODY: u64 = 1024 * 1024;
const CONNECT: Duration = Duration::from_secs(8);
/// How long a plain request may take.
pub const QUICK: Duration = Duration::from_secs(12);

/// An answer, whatever its status.
#[derive(Clone, Debug)]
pub struct Reply {
    pub status: u16,
    /// The body as JSON (`Null`: none, or not JSON).
    pub body: Value,
    /// The `Retry-After` header.
    pub retry_after: Option<Duration>,
}

impl Reply {
    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }

    /// The services' error code (`{"error": {"code"}}` or `{"code"}`), or the status as text.
    pub fn code(&self) -> String {
        let b = &self.body;
        [&b["error"]["code"], &b["code"], &b["error"]]
            .into_iter()
            .find_map(Value::as_str)
            .map_or_else(|| format!("HTTP {}", self.status), |c| crate::clean(c, 60))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
    Put,
    Delete,
}

impl Method {
    fn word(self) -> &'static str {
        match self {
            Method::Get => "GET",
            Method::Post => "POST",
            Method::Put => "PUT",
            Method::Delete => "DELETE",
        }
    }
}

/// One keep-alive client for every service.
#[derive(Clone)]
pub struct Http {
    tls: ureq::Agent,
    /// Services on this computer, by plain HTTP.
    local: ureq::Agent,
}

impl Default for Http {
    fn default() -> Self {
        Http { tls: agent(true), local: agent(false) }
    }
}

fn agent(https_only: bool) -> ureq::Agent {
    ureq::AgentBuilder::new()
        // The program and its version; nothing about the player or the computer.
        .user_agent(concat!("friends-of-duty-infinity/", env!("CARGO_PKG_VERSION")))
        .https_only(https_only)
        .redirects(0)
        .timeout_connect(CONNECT)
        .build()
}

/// Whether `url` names this computer (the only place plain HTTP may go).
pub fn is_local(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("http://") else { return false };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = if authority.starts_with('[') {
        authority.split_inclusive(']').next().unwrap_or_default()
    } else {
        authority.split(':').next().unwrap_or_default()
    };
    matches!(host, "127.0.0.1" | "localhost" | "[::1]")
}

impl Http {
    /// Sends a request. `Err`: the service could not be reached (why, for the log).
    pub fn send(
        &self,
        method: Method,
        url: &str,
        headers: &[(&str, &str)],
        body: Option<&[u8]>,
        wait: Duration,
    ) -> Result<Reply, String> {
        let agent = if is_local(url) { &self.local } else { &self.tls };
        let mut r = agent.request(method.word(), url).timeout(wait);
        for (k, v) in headers {
            r = r.set(k, v);
        }
        let sent = match method {
            Method::Post | Method::Put => r.set("Content-Type", "application/json").send_bytes(body.unwrap_or(b"{}")),
            Method::Get | Method::Delete => r.call(),
        };
        let response = match sent {
            Ok(r) | Err(ureq::Error::Status(_, r)) => r,
            Err(ureq::Error::Transport(t)) => return Err(t.to_string()),
        };
        let retry_after = response.header("retry-after").and_then(|v| v.trim().parse().ok()).map(Duration::from_secs);
        let status = response.status();
        let mut bytes = Vec::new();
        response.into_reader().take(MAX_BODY).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
        Ok(Reply { status, body: serde_json::from_slice(&bytes).unwrap_or(Value::Null), retry_after })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn plain_http_stays_on_this_computer() {
        for yes in ["http://127.0.0.1:7999/x", "http://localhost", "http://[::1]:80/"] {
            assert!(is_local(yes), "{yes}");
        }
        for no in [
            "https://127.0.0.1",
            "http://127.0.0.1.example.com",
            "http://localhost@evil.example/",
            "http://id.anarqz.dev",
        ] {
            assert!(!is_local(no), "{no}");
        }
        assert!(
            Http::default().send(Method::Get, "http://id.example.invalid/", &[], None, QUICK).is_err(),
            "HTTPS only"
        );
    }

    #[test]
    fn errors_are_named() {
        let r = |status, body| Reply { status, body, retry_after: None }.code();
        assert_eq!(r(401, json!({"error": {"code": "WRONG_PIN"}})), "WRONG_PIN");
        assert_eq!(r(403, json!({"code": "BANNED"})), "BANNED");
        assert_eq!(r(502, Value::Null), "HTTP 502");
    }
}

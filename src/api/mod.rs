// SPDX-License-Identifier: GPL-3.0-only
//! Talking to De Lijn (api.delijn.be) and, when you turn it on, Transitous (api.transitous.org).
//! Each has its own HTTP client that can only reach its own host over HTTPS, never follows a
//! redirect, and refuses answers that are unexpectedly large (BodyLimits.kt).

pub mod delijn;
pub mod departures;
pub mod gtfs;
pub mod lenient;
pub mod transitous;

use std::sync::OnceLock;
use std::time::Duration;

use crate::i18n::{f, t};

pub const USER_AGENT: &str = concat!("LijnCtrl/", env!("CARGO_PKG_VERSION"), " (Linux)");

/// Most a De Lijn or Transitous JSON answer may be.
pub const MAX_JSON_BYTES: usize = 16 * 1024 * 1024;
/// Most the GTFS Realtime feed may be as downloaded, and once unpacked.
pub const MAX_FEED_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_FEED_UNPACKED_BYTES: usize = 64 * 1024 * 1024;

/// An error whose text is meant for people, with the HTTP status when there was one.
#[derive(Debug, Clone)]
pub struct ApiError {
    pub code: u16,
    pub message: String,
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for ApiError {}

pub fn fail<T>(code: u16, message: impl Into<String>) -> anyhow::Result<T> {
    Err(ApiError { code, message: message.into() }.into())
}

/// The failure in plain words (friendlyMessage()).
pub fn humanize(err: &anyhow::Error) -> String {
    if let Some(a) = err.downcast_ref::<ApiError>() {
        return a.message.clone();
    }
    for c in err.chain() {
        if let Some(r) = c.downcast_ref::<reqwest::Error>() {
            if r.is_timeout() {
                return t("De Lijn took too long to answer").into();
            }
            if r.is_connect() {
                return t("Can't reach De Lijn. Check your connection.").into();
            }
            if r.is_decode() || r.is_body() {
                return t("Network error").into();
            }
            let s = format!("{r:?}");
            if s.contains("certificate") || s.contains("Certificate") {
                return f("Secure connection failed: {a0}", &[("a0", &t("certificate problem"))]);
            }
            return t("Network error").into();
        }
        if c.downcast_ref::<serde_json::Error>().is_some() {
            return t("Something went wrong").into();
        }
    }
    t("Something went wrong").into()
}

/// For tests on a device: LIJNCTRL_TEST_BASE=http://127.0.0.1:8080 sends De Lijn's and
/// Transitous' requests to a local test server instead (never set in normal use).
pub fn test_base() -> Option<&'static str> {
    static B: OnceLock<Option<String>> = OnceLock::new();
    B.get_or_init(|| crate::hook!("LIJNCTRL_TEST_BASE").ok().filter(|s| s.starts_with("http://127.0.0.1") || s.starts_with("http://localhost")))
        .as_deref()
}

fn build(read_timeout: u64) -> reqwest::Client {
    reqwest::Client::builder().referer(false)
        .user_agent(USER_AGENT)
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(read_timeout))
        .redirect(reqwest::redirect::Policy::none())
        .https_only(test_base().is_none())
        .build()
        .expect("HTTP client")
}

/// The client for api.delijn.be (the API key travels in its header, so it may go nowhere else).
pub fn delijn_http() -> &'static reqwest::Client {
    static C: OnceLock<reqwest::Client> = OnceLock::new();
    C.get_or_init(|| build(30))
}

/// The client for api.transitous.org.
pub fn transitous_http() -> &'static reqwest::Client {
    static C: OnceLock<reqwest::Client> = OnceLock::new();
    C.get_or_init(|| {
        reqwest::Client::builder().referer(false)
            .user_agent(concat!("LijnCtrl/", env!("CARGO_PKG_VERSION"), " (+https://github.com/VoidedKN0X/LijnCtrl-Linux)"))
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(45))
            .redirect(reqwest::redirect::Policy::none())
            .https_only(test_base().is_none())
            .build()
            .expect("HTTP client")
    })
}

/// Only the expected host, over HTTPS (or the local test server).
pub fn check_host(url: &reqwest::Url, host: &str) -> anyhow::Result<()> {
    if test_base().is_some() && matches!(url.host_str(), Some("127.0.0.1") | Some("localhost")) {
        return Ok(());
    }
    if url.scheme() != "https" || url.host_str() != Some(host) {
        return fail(0, f("Blocked a request to {a0}: LijnCtrl doesn't connect there", &[("a0", &url.host_str().unwrap_or("?"))]));
    }
    Ok(())
}

/// Reads at most `max` bytes of an answer; a bigger one is refused.
pub async fn read_limited(mut r: reqwest::Response, max: usize) -> anyhow::Result<Vec<u8>> {
    if r.content_length().is_some_and(|l| l as usize > max) {
        return fail(0, t("The server sent an unexpectedly large answer, so LijnCtrl didn't read it"));
    }
    let mut out = Vec::new();
    while let Some(chunk) = r.chunk().await? {
        out.extend_from_slice(&chunk);
        if out.len() > max {
            return fail(0, t("The server sent an unexpectedly large answer, so LijnCtrl didn't read it"));
        }
    }
    Ok(out)
}

/// Percent-encodes one path segment.
pub fn seg(v: &str) -> String {
    let mut out = String::new();
    for b in v.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

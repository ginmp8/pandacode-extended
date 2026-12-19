//! GitHub device-flow sign-in and the relay's HTTP API.
use super::config::{Account, Build};
use crate::{cloud::http, Result};
use serde_json::{json, Value};
use std::time::{Duration, Instant};

/// Returned when the relay refuses the token: the device was revoked or the token expired.
pub(crate) const SIGNED_OUT: &str = "This computer was signed out of PandaCode Connect.";
/// Sign-in refused because this device id is registered with another key (HTTP 409).
pub(crate) const KEY_CHANGED: &str = "The relay has another key for this device.";
/// Cloudflare challenged the request (`cf-mitigated`): the edge blocked it, the token is fine.
/// Also the relay summary's last error for a challenged live connection (no `/`: diagnostics
/// would scrub it as a path).
pub(crate) const BLOCKED: &str = "The relay was blocked by a Cloudflare challenge. Try another network or turn off your VPN; details are in Settings → Remote access → Diagnostics.";
/// A stable native timeout message consumed by the relay setup UI.
pub(crate) const TIMED_OUT: &str = "The relay did not answer in time.";
const UNREACHABLE: &str = "Could not reach the relay. Check your connection.";
const GITHUB: &str = "https://github.com";
const LIMIT: usize = 1024 * 1024;

pub(crate) struct Flow {
    device_code: String,
    interval: u64,
    expires: Instant,
}

/// Form bodies here carry only validated ASCII tokens, so no escaping is needed.
fn safe(value: &str) -> bool {
    !value.is_empty() && value.len() <= 256 && value.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

async fn github_form(path: &str, body: String) -> Result<Value> {
    let request = http::client(Duration::from_secs(20))?
        .post(format!("{GITHUB}{path}"))
        .header("Accept", "application/json")
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body(body);
    http::send("GitHub", request).await
}

pub(crate) async fn start(build: &Build) -> Result<(Flow, Value)> {
    let reply = github_form("/login/device/code", format!("client_id={}&scope=", build.client_id)).await?;
    let text = |key: &str| reply[key].as_str().map(str::to_owned).ok_or_else(|| format!("GitHub did not start sign-in: {}", reply["error_description"].as_str().unwrap_or("unexpected reply")));
    let (device_code, user_code, verification_uri) = (text("device_code")?, text("user_code")?, text("verification_uri")?);
    if !safe(&device_code) || !verification_uri.starts_with("https://github.com/") {
        return Err("GitHub returned an unexpected sign-in code.".into());
    }
    let expires_in = reply["expires_in"].as_u64().unwrap_or(900).min(3600);
    let flow = Flow { device_code, interval: reply["interval"].as_u64().unwrap_or(5).clamp(1, 60), expires: Instant::now() + Duration::from_secs(expires_in) };
    Ok((flow, json!({"userCode": user_code, "verificationUri": verification_uri, "expiresIn": expires_in})))
}

/// Waits for the user to approve and returns the GitHub token (kept only in memory).
pub(crate) async fn github_token(build: &Build, mut flow: Flow) -> Result<String> {
    let github_token = loop {
        if Instant::now() >= flow.expires {
            return Err("The sign-in code expired. Start again.".into());
        }
        tokio::time::sleep(Duration::from_secs(flow.interval)).await;
        let reply = github_form(
            "/login/oauth/access_token",
            format!("client_id={}&device_code={}&grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Adevice_code", build.client_id, flow.device_code),
        )
        .await?;
        if let Some(token) = reply["access_token"].as_str() {
            break token.to_owned();
        }
        match reply["error"].as_str() {
            Some("authorization_pending") => {}
            Some("slow_down") => flow.interval = (flow.interval + 5).min(60),
            Some("expired_token") => return Err("The sign-in code expired. Start again.".into()),
            Some("access_denied") => return Err("Sign-in was cancelled on GitHub.".into()),
            _ => return Err(format!("GitHub sign-in failed: {}", reply["error_description"].as_str().or(reply["error"].as_str()).unwrap_or("unexpected reply"))),
        }
    };
    Ok(github_token)
}

/// Trades the GitHub token for a relay token. A 409 comes back as [`KEY_CHANGED`].
pub(crate) async fn register(build: &Build, github_token: &str, device: Value) -> Result<(String, Account)> {
    let reply = request(build, None, reqwest::Method::POST, "/v1/auth/github", Some(json!({"githubToken": github_token, "device": device}))).await?;
    let token = reply["token"].as_str().filter(|token| token.len() <= 4096).ok_or("The relay did not return a token.")?.to_owned();
    let account = serde_json::from_value::<Account>(reply["account"].clone()).map_err(|_| "The relay returned an unreadable account.")?;
    Ok((token, account))
}

/// An authenticated relay call. A refused token comes back as [`SIGNED_OUT`].
pub(crate) async fn relay(build: &Build, token: &str, method: reqwest::Method, path: &str) -> Result<Value> {
    request(build, Some(token), method, path, None).await
}

async fn request(build: &Build, token: Option<&str>, method: reqwest::Method, path: &str, body: Option<Value>) -> Result<Value> {
    request_with_timeout(build, token, method, path, body, Duration::from_secs(20)).await
}

async fn request_with_timeout(build: &Build, token: Option<&str>, method: reqwest::Method, path: &str, body: Option<Value>, timeout: Duration) -> Result<Value> {
    let mut request = http::client(timeout)?.request(method, format!("{}{path}", build.relay));
    if let Some(token) = token {
        request = request.bearer_auth(token);
    }
    if let Some(body) = body {
        request = request.header("Content-Type", "application/json").body(body.to_string());
    }
    let mut response = request.send().await.map_err(|e| if e.is_timeout() { TIMED_OUT } else { UNREACHABLE })?;
    let status = response.status().as_u16();
    let challenged = response.headers().contains_key("cf-mitigated");
    // Enforce the decoded body budget before appending each chunk, not after buffering the response.
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| "The relay's response was cut off.")? {
        if chunk.len() > LIMIT - bytes.len() {
            return Err("The relay sent a response that is too large.".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    let value: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    match status {
        200..=299 => Ok(value),
        _ if challenged => {
            super::diagnostics::record("relay.blocked", format!("Cloudflare challenged {path} (HTTP {status})"));
            Err(BLOCKED.into())
        }
        401 if token.is_some() => Err(SIGNED_OUT.into()),
        409 if token.is_none() => Err(KEY_CHANGED.into()),
        _ => Err(value["error"].as_str().map(|error| format!("Relay: {}", error.chars().take(300).collect::<String>())).unwrap_or_else(|| format!("The relay returned HTTP {status}."))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A loopback relay answering every request with `head` and a JSON error body.
    async fn relay_answering(head: &'static str) -> Build {
        relay_answering_with_body(head, br#"{"error":"edge said no"}"#.to_vec()).await
    }

    async fn relay_answering_with_body(head: &'static str, body: Vec<u8>) -> Build {
        let mut reply = format!("{head}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).into_bytes();
        reply.extend_from_slice(&body);
        relay_answering_raw(reply).await
    }

    async fn relay_answering_raw(reply: Vec<u8>) -> Build {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let mut request = Vec::new();
                let mut buf = [0u8; 1024];
                while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                    match stream.read(&mut buf).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => request.extend_from_slice(&buf[..n]),
                    }
                }
                let _ = stream.write_all(&reply).await;
            }
        });
        Build { relay: format!("http://127.0.0.1:{port}"), client_id: "test".into() }
    }

    #[tokio::test]
    async fn relay_timeout_keeps_the_setup_ui_error_contract() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let peer = tokio::spawn(async move {
            let (_stream, _) = listener.accept().await.unwrap();
            std::future::pending::<()>().await;
        });
        let build = Build { relay: format!("http://127.0.0.1:{port}"), client_id: "test".into() };
        let error = request_with_timeout(&build, Some("token"), reqwest::Method::GET, "/v1/devices", None, Duration::from_millis(100)).await.unwrap_err();
        peer.abort();
        assert_eq!(error, TIMED_OUT);
    }

    #[tokio::test]
    async fn relay_response_stays_within_body_budget() {
        let mut body = vec![b' '; LIMIT];
        body[..2].copy_from_slice(b"{}");
        let build = relay_answering_with_body("HTTP/1.1 200 OK", body.clone()).await;
        assert_eq!(relay(&build, "token", reqwest::Method::GET, "/v1/devices").await.unwrap(), json!({}));
        body.push(b' ');
        let build = relay_answering_with_body("HTTP/1.1 200 OK", body).await;
        assert_eq!(relay(&build, "token", reqwest::Method::GET, "/v1/devices").await.unwrap_err(), "The relay sent a response that is too large.");
    }

    #[tokio::test]
    async fn oversized_relay_body_is_rejected_before_waiting_for_its_end() {
        let mut reply = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n".to_vec();
        for size in [LIMIT / 2, LIMIT / 2 + 1] {
            reply.extend_from_slice(format!("{size:x}\r\n").as_bytes());
            reply.resize(reply.len() + size, b' ');
            reply.extend_from_slice(b"\r\n");
        }
        // No final chunk: the reader must apply the size cap before inspecting the end.
        let build = relay_answering_raw(reply).await;
        assert_eq!(relay(&build, "token", reqwest::Method::GET, "/v1/devices").await.unwrap_err(), "The relay sent a response that is too large.");
    }

    #[tokio::test]
    async fn a_challenged_response_never_signs_out() {
        let get = |build: Build| async move { relay(&build, "token", reqwest::Method::GET, "/v1/devices").await.unwrap_err().to_string() };
        assert_eq!(get(relay_answering("HTTP/1.1 403 Forbidden\r\ncf-mitigated: challenge").await).await, BLOCKED);
        assert_eq!(get(relay_answering("HTTP/1.1 401 Unauthorized\r\ncf-mitigated: challenge").await).await, BLOCKED);
        assert_eq!(get(relay_answering("HTTP/1.1 401 Unauthorized").await).await, SIGNED_OUT);
        assert_eq!(get(relay_answering("HTTP/1.1 403 Forbidden").await).await, "Relay: edge said no");
        let register = relay_answering("HTTP/1.1 409 Conflict\r\ncf-mitigated: challenge").await;
        let refused = request(&register, None, reqwest::Method::POST, "/v1/auth/github", Some(json!({}))).await.unwrap_err().to_string();
        assert_eq!(refused, BLOCKED, "a challenged sign-in is not a key change");
    }
}

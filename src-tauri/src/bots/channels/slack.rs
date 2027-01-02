//! Slack through Socket Mode: an outbound WebSocket, so no public URL is needed.
//! The Slack app needs Socket Mode on, an app-level token (`xapp-`, scope
//! `connections:write`), a bot token (`xoxb-`, scopes `chat:write`, `app_mentions:read`,
//! `im:history`) and the `app_mention` and `message.im` events.

use super::{client, handle_inbound, secrets, update_status, Channel};
use crate::Result;
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::Message;

const API: &str = "https://slack.com/api";

fn error_text(method: &str, error: &str) -> String {
    match error {
        "invalid_auth" | "not_authed" | "account_inactive" | "token_revoked" | "missing_scope" | "not_allowed_token_type" => format!("auth:Slack refused the token ({error}). Check the app's tokens and scopes."),
        // Slack answers a mangled token this way; it usually means part of it was cut off when copying.
        "internal_error" if method == "auth.test" => "auth:Slack couldn't read that bot token. Copy the whole Bot User OAuth Token again.".into(),
        _ => format!("Slack: {error}"),
    }
}

async fn call(token: &str, method: &str, body: &Value) -> Result<Value> {
    // Slack asks for an explicit charset on JSON bodies.
    let response = client()?
        .post(format!("{API}/{method}"))
        .bearer_auth(token)
        .header(reqwest::header::CONTENT_TYPE, "application/json; charset=utf-8")
        .body(body.to_string())
        .send()
        .await
        .map_err(|e| e.to_string())?;
    let value: Value = response.json().await.map_err(|_| "Slack sent an unreadable response.".to_owned())?;
    if value["ok"].as_bool() != Some(true) {
        let error = value["error"].as_str().unwrap_or("request_failed");
        return Err(error_text(method, error));
    }
    Ok(value)
}

/// What an Events API event asks for: (sender, thread, text), or `None` to ignore it.
pub(crate) fn inbound(event: &Value, bot_user: &str) -> Option<(String, String, String)> {
    if event["bot_id"].is_string() || event["subtype"].is_string() {
        return None;
    }
    let kind = event["type"].as_str()?;
    let direct = event["channel_type"].as_str() == Some("im");
    if !(kind == "app_mention" || kind == "message" && direct) {
        return None;
    }
    let user = event["user"].as_str()?.to_owned();
    let channel = event["channel"].as_str()?;
    let text = event["text"].as_str()?.replace(&format!("<@{bot_user}>"), "").trim().to_owned();
    if text.is_empty() {
        return None;
    }
    // Direct messages are one conversation; channel mentions continue in their thread.
    let thread = if direct { channel.to_owned() } else { format!("{channel}|{}", event["thread_ts"].as_str().or(event["ts"].as_str())?) };
    Some((user, thread, text))
}

pub(crate) async fn run(app: &tauri::AppHandle, channel: &Channel, mut stop: tokio::sync::watch::Receiver<bool>) -> Result<()> {
    let bot_token = secrets::get(&channel.id, "token").ok_or("auth:The Slack bot token is missing.")?;
    let app_token = secrets::get(&channel.id, "app_token").ok_or("auth:The Slack app-level token is missing.")?;
    let me = call(&bot_token, "auth.test", &json!({})).await?;
    let bot_user = me["user_id"].as_str().unwrap_or_default().to_owned();
    let team = me["team"].as_str().unwrap_or("Slack").to_owned();
    let url = call(&app_token, "apps.connections.open", &json!({})).await?["url"].as_str().ok_or("Slack did not return a socket URL.")?.to_owned();
    let (mut socket, _) = tokio_tungstenite::connect_async(url.as_str()).await.map_err(|e| format!("Could not open Slack's socket: {e}"))?;
    update_status(app, &channel.id, &format!("Connected to {team}"));
    loop {
        let frame = tokio::select! {
            frame = socket.next() => frame,
            _ = stop.changed() => { let _ = socket.close(None).await; return Ok(()); }
        };
        let text = match frame {
            Some(Ok(Message::Text(text))) => text.to_string(),
            Some(Ok(Message::Ping(data))) => {
                let _ = socket.send(Message::Pong(data)).await;
                continue;
            }
            Some(Ok(Message::Close(_))) | None => return Ok(()),
            Some(Ok(_)) => continue,
            Some(Err(error)) => return Err(error.to_string()),
        };
        let envelope: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        if let Some(id) = envelope["envelope_id"].as_str() {
            socket.send(Message::text(json!({"envelope_id": id}).to_string())).await.map_err(|e| e.to_string())?;
        }
        match envelope["type"].as_str() {
            Some("disconnect") => return Ok(()),
            Some("events_api") => {
                let Some((user, thread, text)) = inbound(&envelope["payload"]["event"], &bot_user) else { continue };
                let name = display_name(&bot_token, &user).await;
                let (app, channel_id) = (app.clone(), channel.id.clone());
                tauri::async_runtime::spawn(async move { handle_inbound(&app, &channel_id, &user, &name, &thread, &text).await });
            }
            _ => {}
        }
    }
}

async fn display_name(token: &str, user: &str) -> String {
    if !user.chars().all(|c| c.is_ascii_alphanumeric()) {
        return user.to_owned();
    }
    // users.info reads its arguments from the query string, not a JSON body.
    let request = client().map(|client| client.get(format!("{API}/users.info?user={user}")).bearer_auth(token));
    let profile = match request {
        Ok(request) => match request.send().await {
            Ok(response) => response.json::<Value>().await.ok().filter(|value| value["ok"].as_bool() == Some(true)),
            Err(_) => None,
        },
        Err(_) => None,
    };
    profile
        .as_ref()
        .and_then(|value| value["user"]["profile"]["display_name"].as_str().filter(|n| !n.is_empty()).or(value["user"]["real_name"].as_str()))
        .unwrap_or(user)
        .to_owned()
}

/// Checks both tokens: the bot token can post, and the app token can open a Socket Mode connection.
pub(crate) async fn verify(bot_token: &str, app_token: &str) -> Result<super::Identity> {
    let me = call(bot_token, "auth.test", &json!({})).await.map_err(|error| {
        if error.contains("invalid_auth") || error.contains("not_authed") || error.contains("token_revoked") {
            "auth:Slack didn't accept the bot token. Copy the Bot User OAuth Token from OAuth & Permissions; if you changed scopes, reinstall the app first.".to_owned()
        } else {
            error
        }
    })?;
    call(app_token, "apps.connections.open", &json!({})).await.map_err(|error| {
        if error.contains("not_allowed_token_type") || error.contains("invalid_auth") {
            "auth:The app-level token was not accepted. Create one under Basic Information → App-Level Tokens with the connections:write scope.".to_owned()
        } else if error.contains("socket") || error.contains("not_enabled") {
            "auth:Turn on Socket Mode for this Slack app (Settings → Socket Mode).".to_owned()
        } else {
            error
        }
    })?;
    let team = me["team"].as_str().unwrap_or("Slack");
    let user = me["user"].as_str().unwrap_or("bot");
    Ok(super::Identity { name: format!("@{user} in {team}"), link: me["url"].as_str().map(str::to_owned), ..Default::default() })
}

/// The exact `chat.postMessage` payload existing callers send; a stable
/// `client_msg_id` is added only when a caller supplies one.
pub(crate) fn chat_post_body(thread: &str, text: &str, client_msg_id: Option<&str>) -> Value {
    let (target, thread_ts) = thread.split_once('|').map_or((thread, None), |(c, ts)| (c, Some(ts)));
    let mut body = json!({"channel": target, "text": text, "unfurl_links": false});
    if let Some(ts) = thread_ts {
        body["thread_ts"] = json!(ts);
    }
    if let Some(id) = client_msg_id {
        body["client_msg_id"] = json!(id);
    }
    body
}

/// Bounded Slack message timestamp: ASCII digits, one dot, digits on both
/// sides, at most 32 bytes. Rejects empty, control, letters and unexpected ids.
pub(crate) const MAX_SLACK_TS_LEN: usize = 32;

pub(crate) fn valid_slack_ts(ts: &str) -> bool {
    if ts.is_empty() || ts.len() > MAX_SLACK_TS_LEN || !ts.is_ascii() {
        return false;
    }
    let mut dots = 0;
    let mut before = 0;
    let mut after = 0;
    for byte in ts.bytes() {
        match byte {
            b'0'..=b'9' if dots == 0 => before += 1,
            b'0'..=b'9' => after += 1,
            b'.' if dots == 0 => dots = 1,
            _ => return false,
        }
    }
    dots == 1 && before > 0 && after > 0
}

/// Structured outcome of `chat.postMessage`. Only `Accepted` carries a valid
/// Slack `ts` and may mark a delivery sent. `Rejected` is a parsed Slack `ok:false`
/// answer (definitely not posted, safe for bounded retry). `Uncertain` covers any
/// ambiguous outcome where Slack may or may not have accepted the message; it must
/// never be retried automatically.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PostResult {
    Accepted(String),
    Rejected(String),
    Uncertain(String),
}

/// Classifies a parsed `chat.postMessage` JSON response. Missing or malformed
/// `ts`, unexpected `channel` and malformed `ok` are uncertain; only a parsed
/// `ok:false` is a definite rejection.
pub(crate) fn classify_post_response(value: &Value, expected_channel: &str) -> PostResult {
    match value.get("ok").and_then(Value::as_bool) {
        Some(true) => {}
        Some(false) => {
            let error = value.get("error").and_then(Value::as_str).unwrap_or("request_failed");
            return PostResult::Rejected(
                error_text("chat.postMessage", error)
                    .trim_start_matches("auth:")
                    .to_owned(),
            );
        }
        None => {
            return PostResult::Uncertain(
                "Slack sent an unreadable response; delivery is uncertain and it was not resent.".to_owned(),
            );
        }
    }
    if let Some(channel) = value.get("channel") {
        if channel.as_str() != Some(expected_channel) {
            return PostResult::Uncertain(
                "Slack acknowledged a different channel; delivery is uncertain and it was not resent.".to_owned(),
            );
        }
    }
    match value.get("ts").and_then(Value::as_str) {
        Some(ts) if valid_slack_ts(ts) => PostResult::Accepted(ts.to_owned()),
        _ => PostResult::Uncertain(
            "Slack did not return a valid message timestamp; delivery is uncertain and it was not resent.".to_owned(),
        ),
    }
}

/// Posts through the existing Slack bot token path and returns a structured
/// acceptance result instead of flattening ambiguous outcomes into an error.
pub(crate) async fn post_with_client_msg_id(
    channel: &Channel,
    thread: &str,
    text: &str,
    client_msg_id: Option<&str>,
) -> PostResult {
    let Some(token) = secrets::get(&channel.id, "token") else {
        return PostResult::Rejected("The Slack bot token is missing.".to_owned());
    };
    let body = chat_post_body(thread, text, client_msg_id);
    let (expected_channel, _) = thread.split_once('|').map_or((thread, None), |(c, ts)| (c, Some(ts)));
    let request = match client() {
        Ok(client) => client
            .post(format!("{API}/chat.postMessage"))
            .bearer_auth(&token)
            .header(reqwest::header::CONTENT_TYPE, "application/json; charset=utf-8")
            .body(body.to_string()),
        Err(error) => {
            return PostResult::Rejected(format!("Slack client is unavailable: {error}"));
        }
    };
    let response = match request.send().await {
        Ok(response) => response,
        Err(error) => {
            return PostResult::Uncertain(format!(
                "Slack request failed before a response; delivery is uncertain and it was not resent: {error}"
            ));
        }
    };
    let value: Value = match response.json().await {
        Ok(value) => value,
        Err(_) => {
            return PostResult::Uncertain(
                "Slack sent an unreadable response; delivery is uncertain and it was not resent.".to_owned(),
            );
        }
    };
    classify_post_response(&value, expected_channel)
}

/// Sends a message through the existing Slack bot token path and returns Slack's `ts`.
pub(crate) async fn send_with_client_msg_id(
    channel: &Channel,
    thread: &str,
    text: &str,
    client_msg_id: Option<&str>,
) -> Result<String> {
    match post_with_client_msg_id(channel, thread, text, client_msg_id).await {
        PostResult::Accepted(ts) => Ok(ts),
        PostResult::Rejected(error) | PostResult::Uncertain(error) => Err(error),
    }
}

pub(crate) async fn send(channel: &Channel, thread: &str, text: &str) -> Result<()> {
    send_with_client_msg_id(channel, thread, text, None).await.map(|_| ())
}

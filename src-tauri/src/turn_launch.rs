//! Turn launches whose origin is fixed by where they come from: the webview's send command
//! and the launches nobody at this Mac started (agent tools, bots). See `turn_origin`.

use crate::turn_origin::Origin;
use crate::{AppState, Result};
use tauri::State;

/// Digest for a webview-delivered queue entry: the opaque token from `queue_take` when the
/// webview returns it, otherwise the digest of the payload the caller supplied. Promotion
/// requires this to match the native take receipt exactly and still validates the delivered
/// text, attachment kinds, image ids and moodboard ids against the exact taken payload, so the
/// supplied digest is a receipt check and never a bypass.
pub(crate) fn taken_delivery_digest(
    text: &str,
    image_ids: Option<&[String]>,
    supplied: Option<&str>,
) -> Result<crate::turn_origin::Digest> {
    match supplied {
        Some(value) => crate::turn_origin::parse_digest_hex(value)
            .ok_or_else(|| "This queued message has an invalid native take receipt.".into()),
        None => Ok(crate::turn_origin::entry_digest(
            text,
            &crate::bots::gateway::image_attachments(image_ids.unwrap_or(&[])),
        )),
    }
}

/// The webview's send: unattended unless `attended: true`, a queued entry's recorded origin or
/// a `follow_up`'s run origin says otherwise (`turn_origin::send_origin`). In a module so the
/// crate's own callers (headless, overlay) keep `crate::send_message`.
pub(crate) mod send_command {
    use crate::{AppState, Result};
    use tauri::State;

    #[tauri::command]
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn send_message(
        app: tauri::AppHandle,
        state: State<'_, AppState>,
        session_id: String,
        text: String,
        image_ids: Option<Vec<String>>,
        moodboard_ids: Option<Vec<String>>,
        queue_entry_id: Option<String>,
        follow_up: Option<bool>,
        attended: Option<bool>,
        queue_entry_digest: Option<String>,
    ) -> Result<()> {
        let delivery_digest = if queue_entry_id.is_some() {
            Some(super::taken_delivery_digest(&text, image_ids.as_deref(), queue_entry_digest.as_deref())?)
        } else { None };
        let origin = crate::turn_origin::send_origin(&session_id, queue_entry_id.as_deref(), follow_up, attended);
        let promoted = if let (Some(entry_id), Some(digest)) = (queue_entry_id.as_deref(), delivery_digest) {
            let store = state.store.lock().map_err(|e| e.to_string())?;
            crate::bots::shared_channels::promote_webview_taken_entry(
                &store, &session_id, entry_id, &text, digest,
                image_ids.as_deref().unwrap_or(&[]), moodboard_ids.as_deref().unwrap_or(&[]),
            )?
        } else { None };
        let rollback_store = state.store.clone();
        if let Err(error) = crate::send_message_from(
            app, state, session_id.clone(), text, image_ids, moodboard_ids, origin,
        ).await {
            if let Some(request) = &promoted {
                if let Ok(store) = rollback_store.lock() {
                    if let Err(rollback) = crate::bots::shared_channels::rollback_promotion(
                        &store, &session_id, queue_entry_id.as_deref(), request,
                    ) {
                        eprintln!("Could not restore bot request after failed send: {rollback}");
                    }
                }
            }
            if let Some(entry_id) = queue_entry_id.as_deref().filter(|_| promoted.is_none()) {
                crate::turn_origin::release_promoted(entry_id);
            }
            return Err(error);
        }
        crate::turn_origin::delivered(queue_entry_id.as_deref());
        Ok(())
    }
}

/// A turn an agent tool starts in another task (`start_task`, `send_message`): nobody at this
/// Mac asked for it, so it is unattended and gets no host computer tools.
pub(crate) async fn launch_agent_started(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    session_id: String,
    text: Option<String>,
    expected_project: Option<String>,
) -> Result<()> {
    crate::launch_operation_admitted(
        app,
        state,
        session_id,
        text,
        None,
        crate::OperationAdmission { native_claim: None, 
            expected_project,
            goal: None,
            team: None,
            cloud_attach: false,
            kind: None,
            command: None,
            retry: None,
            origin: Origin::Unattended,
        },
    )
    .await
}

/// A turn nobody at this Mac started, with attachments: an agent tool's, or a bot's chat turn
/// (`bots::gateway`, `bots::failover`), so a webview follow-up after the thread leaves its bot
/// still takes an unattended origin.
pub(crate) async fn launch_unattended(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    session_id: String,
    text: Option<String>,
    image_ids: Option<Vec<String>>,
    expected_project: Option<String>,
) -> Result<()> {
    crate::launch_operation_admitted(
        app,
        state,
        session_id,
        text,
        image_ids,
        crate::OperationAdmission { native_claim: None, 
            expected_project,
            goal: None,
            team: None,
            cloud_attach: false,
            kind: None,
            command: None,
            retry: None,
            origin: Origin::Unattended,
        },
    )
    .await
}

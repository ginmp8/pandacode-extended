//! Desktop Settings only. Issuance authenticates a future connection; it does
//! not grant that connection any permission to read or run PandaCode tasks.

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct PendingPairing {
    client_id: String,
    credential: String,
}

#[tauri::command]
async fn issue_pairing(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, crate::AppState>,
    display_name: String,
) -> crate::Result<PendingPairing> {
    // The inlined plugin ACL also restricts this command to the local main webview.
    if window.label() != "main" {
        return Err("Open PandaCode Settings to enroll an MCP client.".into());
    }

    #[cfg(target_os = "windows")]
    {
        let mut store = state.store.lock().map_err(|_| "Could not open MCP enrollment.")?;
        if !crate::feature_controls::get().local_mcp_enabled {
            return Err("Enable local MCP before enrolling a client.".into());
        }
        let (client_id, credential) = crate::local_mcp::pairing::store::issue_pending(
            &mut store.db,
            &display_name,
            crate::storage::now(),
        )?;
        Ok(PendingPairing {
            client_id,
            credential,
        })
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (state, display_name);
        Err("Local MCP enrollment is available only on Windows.".into())
    }
}

fn require_owner_window(window: &tauri::WebviewWindow) -> crate::Result<()> {
    // In addition to the inlined, local-only main-webview ACL.
    if window.label() != "main" || !cfg!(target_os = "windows") {
        return Err("Open PandaCode Settings on Windows to manage local MCP clients.".into());
    }
    Ok(())
}

#[tauri::command]
async fn list_clients(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, crate::AppState>,
) -> crate::Result<serde_json::Value> {
    require_owner_window(&window)?;
    #[cfg(not(test))]
    {
        let snapshot = crate::local_mcp::service::local_mcp_clients_get(state).await?;
        serde_json::to_value(snapshot).map_err(|error| error.to_string())
    }
    #[cfg(test)]
    {
        let _ = state;
        Err("Local MCP client management is unavailable in this test build.".into())
    }
}

#[tauri::command]
async fn grant_client(
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
    state: tauri::State<'_, crate::AppState>,
    client_id: String,
    capabilities: Vec<String>,
    scope: crate::local_mcp::grant_scope::OwnerProjectScope,
) -> crate::Result<serde_json::Value> {
    require_owner_window(&window)?;
    #[cfg(not(test))]
    {
        let snapshot = crate::local_mcp::service::local_mcp_client_grant(
            app, state, client_id, capabilities, scope,
        ).await?;
        serde_json::to_value(snapshot).map_err(|error| error.to_string())
    }
    #[cfg(test)]
    {
        let _ = (app, state, client_id, capabilities, scope);
        Err("Local MCP client management is unavailable in this test build.".into())
    }
}

#[tauri::command]
async fn revoke_client(
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
    state: tauri::State<'_, crate::AppState>,
    client_id: String,
) -> crate::Result<serde_json::Value> {
    require_owner_window(&window)?;
    #[cfg(not(test))]
    {
        let snapshot = crate::local_mcp::service::local_mcp_client_revoke(app, state, client_id).await?;
        serde_json::to_value(snapshot).map_err(|error| error.to_string())
    }
    #[cfg(test)]
    {
        let _ = (app, state, client_id);
        Err("Local MCP client management is unavailable in this test build.".into())
    }
}

pub(crate) fn init() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    tauri::plugin::Builder::new("local-mcp-enrollment")
        .invoke_handler(tauri::generate_handler![issue_pairing, list_clients, grant_client, revoke_client])
        .build()
}

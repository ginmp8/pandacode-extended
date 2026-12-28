//! Persisted opt-in switches for actions initiated by PandaCode itself.
use serde::{Deserialize, Serialize};
use std::sync::{Mutex, OnceLock};
use tauri::Emitter;

const SERVICE: &str = "app.pandacode.feature-controls";
const KEY: &str = "settings";

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub agent_update_checks: bool,
    pub cloud_credential_transfer: bool,
    pub agent_cloud_management: bool,
    pub external_mcp_servers: bool,
    /// App-wide MCP is opt-in and only available through the local Windows pipe.
    pub local_mcp_enabled: bool,
    /// Global pause. Per-bot and per-channel preferences are preserved.
    pub bots_paused: bool,
}

static CURRENT: OnceLock<Mutex<Settings>> = OnceLock::new();
static OPERATIONS: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();

fn state() -> &'static Mutex<Settings> {
    CURRENT.get_or_init(|| Mutex::new(Settings::default()))
}

pub fn setup() {
    let mut settings = crate::secret_store::get(SERVICE, KEY)
        .and_then(|value| serde_json::from_str::<Settings>(&value).ok())
        .unwrap_or_default();
    settings = normalize_loaded(settings, cfg!(target_os = "windows"));
    let _ = CURRENT.set(Mutex::new(settings));
}

fn normalize_loaded(mut settings: Settings, local_mcp_supported: bool) -> Settings {
    if !local_mcp_supported {
        settings.local_mcp_enabled = false;
    }
    settings
}

fn validate_local_mcp_enable(
    key: &str,
    enabled: bool,
    local_mcp_supported: bool,
) -> crate::Result<()> {
    if key == "localMcpEnabled" && enabled && !local_mcp_supported {
        return Err("App-wide local MCP is currently supported only on Windows. Use PandaCode on Windows to enable it.".into());
    }
    Ok(())
}

fn validated_update<T>(
    key: &str,
    enabled: bool,
    local_mcp_supported: bool,
    update: impl FnOnce() -> crate::Result<T>,
) -> crate::Result<T> {
    validate_local_mcp_enable(key, enabled, local_mcp_supported)?;
    update()
}

fn next_settings(current: Settings, key: &str, enabled: bool) -> crate::Result<(Settings, bool)> {
    let mut next = current;
    match key {
        "agentUpdateChecks" => next.agent_update_checks = enabled,
        "cloudCredentialTransfer" => next.cloud_credential_transfer = enabled,
        "agentCloudManagement" => next.agent_cloud_management = enabled,
        "externalMcpServers" => next.external_mcp_servers = enabled,
        "localMcpEnabled" => next.local_mcp_enabled = enabled,
        "botsPaused" => next.bots_paused = enabled,
        _ => return Err("Unknown feature control.".into()),
    }
    Ok((next, next != current))
}

pub fn get() -> Settings {
    *state()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn update(key: &str, enabled: bool) -> crate::Result<(Settings, bool)> {
    let mut current = state()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let (next, changed) = next_settings(*current, key, enabled)?;
    if !changed {
        return Ok((next, false));
    }
    crate::secret_store::set(
        SERVICE,
        KEY,
        &serde_json::to_string(&next).map_err(|error| error.to_string())?,
    )?;
    *current = next;
    Ok((next, true))
}

#[tauri::command]
pub async fn feature_controls_get() -> crate::Result<Settings> {
    Ok(get())
}

#[tauri::command]
pub async fn feature_controls_set(
    app: tauri::AppHandle,
    key: String,
    enabled: bool,
) -> crate::Result<Settings> {
    // Serialize runtime transitions too: a quick pause/resume cannot restart
    // channels before the preceding pause has finished stopping them.
    let _turn = OPERATIONS.get_or_init(Default::default).lock().await;
    let (settings, changed) = validated_update(&key, enabled, cfg!(target_os = "windows"), || {
        update(&key, enabled)
    })?;
    if key == "localMcpEnabled" {
        #[cfg(not(test))]
        let transition = if enabled {
            crate::local_mcp::service::set_enabled(&app, true)
        } else {
            crate::local_mcp::service::disable_and_stop(&app).await
        };
        #[cfg(not(test))]
        if let Err(error) = transition {
            if enabled && changed {
                let _ = update("localMcpEnabled", !enabled);
            } else if changed {
                // The listener remains off even if a native task could not be stopped.
                let _ = app.emit("feature-controls-changed", settings);
            }
            return Err(error);
        }
        #[cfg(test)]
        let _ = (&app, enabled, changed);
    }
    if changed && key == "botsPaused" {
        if enabled {
            crate::bots::pause_all(&app).await;
        } else {
            crate::bots::channels::start_all(app.clone());
        }
    }
    if changed {
        let _ = app.emit("feature-controls-changed", settings);
    }
    Ok(settings)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_new_control_requires_explicit_opt_in() {
        let settings = Settings::default();
        assert!(!settings.agent_update_checks);
        assert!(!settings.cloud_credential_transfer);
        assert!(!settings.agent_cloud_management);
        assert!(!settings.external_mcp_servers);
        assert!(!settings.local_mcp_enabled);
        assert!(!settings.bots_paused);
    }

    #[test]
    fn partial_settings_keep_safe_defaults() {
        let settings: Settings = serde_json::from_str(r#"{"agentUpdateChecks":true}"#).unwrap();
        assert!(settings.agent_update_checks);
        assert!(!settings.cloud_credential_transfer);
        assert!(!settings.agent_cloud_management);
        assert!(!settings.external_mcp_servers);
        assert!(!settings.local_mcp_enabled);
        assert!(!settings.bots_paused);
    }

    #[test]
    fn unsupported_local_mcp_enable_is_rejected_before_settings_can_change() {
        let mut persisted = Settings {
            local_mcp_enabled: false,
            bots_paused: true,
            ..Settings::default()
        };
        let result = validated_update("localMcpEnabled", true, false, || {
            persisted.local_mcp_enabled = true;
            Ok(())
        });
        assert!(result.unwrap_err().contains("only on Windows"));
        assert!(!persisted.local_mcp_enabled);
        assert!(persisted.bots_paused);
    }

    #[test]
    fn stale_non_windows_local_mcp_is_normalized_without_changing_other_flags() {
        let stored = Settings {
            local_mcp_enabled: true,
            external_mcp_servers: true,
            bots_paused: true,
            ..Settings::default()
        };
        let loaded = normalize_loaded(stored, false);
        assert!(!loaded.local_mcp_enabled);
        assert!(loaded.external_mcp_servers);
        assert!(loaded.bots_paused);
    }

    #[test]
    fn windows_enable_and_idempotent_disable_remain_allowed() {
        assert!(validated_update("localMcpEnabled", true, true, || Ok(())).is_ok());
        let disabled = Settings::default();
        assert_eq!(
            next_settings(disabled, "localMcpEnabled", false).unwrap(),
            (disabled, false)
        );
    }
}

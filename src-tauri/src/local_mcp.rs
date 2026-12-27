//! The client transport runs on Windows. Keep owner authorization, database
//! migration, and task lifecycle safeguards available on every platform.

#[cfg(not(test))]
#[path = "local_mcp/admission.rs"]
mod admission;
#[path = "local_mcp/availability.rs"]
#[cfg(any(target_os = "windows", test))]
mod availability;
#[cfg(not(test))]
use self::admission::{AdmissionBarrier, AdmissionGate};
#[cfg(all(not(test), target_os = "windows"))]
#[path = "local_mcp/connection_lifecycle.rs"]
mod connection_lifecycle;
#[cfg(any(target_os = "windows", test))]
#[path = "local_mcp/protocol.rs"]
mod protocol;
#[cfg(any(target_os = "windows", test))]
pub(crate) use self::protocol::AuthenticatedClient;
#[cfg(all(not(test), target_os = "windows"))]
use self::protocol::{Protocol, ToolCall, ToolExecutor, ToolFailure};
#[cfg(all(not(test), target_os = "windows"))]
use self::protocol::{MAX_TOOL_REQUEST_BYTES, MAX_TOOL_RESULT_BYTES};
#[path = "local_mcp/receipt_decision.rs"]
mod receipt_decision;
#[path = "local_mcp/receipt_store.rs"]
pub(crate) mod receipt_store;
#[path = "local_mcp/run_observation.rs"]
pub(crate) mod run_observation;
#[path = "local_mcp/test_observation.rs"]
pub(crate) mod test_observation;
#[cfg(any(target_os = "windows", test))]
#[path = "local_mcp/task_contract.rs"]
mod task_contract;
#[cfg(any(target_os = "windows", test))]
#[path = "local_mcp/status_projection.rs"]
mod status_projection;

#[path = "local_mcp/authorization.rs"]
pub(crate) mod authorization;
#[path = "local_mcp/grant_scope.rs"]
pub(crate) mod grant_scope;
#[path = "local_mcp/pairing.rs"]
pub mod pairing;

#[cfg(not(test))]
#[path = "local_mcp/receipts.rs"]
pub(crate) mod receipts;
#[cfg(not(test))]
#[path = "local_mcp/service.rs"]
pub(crate) mod service;
#[cfg(any(target_os = "windows", test))]
#[path = "local_mcp/task_settings.rs"]
pub(crate) mod task_settings;
#[cfg(any(target_os = "windows", test))]
#[path = "local_mcp/task_observation.rs"]
mod task_observation;
#[cfg(any(target_os = "windows", test))]
#[path = "local_mcp/delivery.rs"]
mod delivery;
#[cfg(any(target_os = "windows", test))]
#[path = "local_mcp/turn_claim.rs"]
pub(crate) mod turn_claim;
#[cfg(target_os = "windows")]
#[path = "local_mcp/transport.rs"]
pub(crate) mod transport;

#[cfg(test)]
pub(crate) mod service {
    pub(crate) fn set_enabled(_: &tauri::AppHandle, _: bool) -> Result<(), String> {
        Ok(())
    }
    pub(crate) fn stop(_: &tauri::AppHandle) {}

    #[tauri::command]
    pub async fn local_mcp_ui_reply(
        _request_id: String,
        _response: serde_json::Value,
    ) -> Result<(), String> {
        Ok(())
    }

}

//! Windows desktop MCP wiring and portable contract modules.

#[cfg(not(test))]
#[path = "local_mcp/admission.rs"]
mod admission;
#[cfg(not(test))]
use self::admission::{AdmissionBarrier, AdmissionGate, AdmissionPermit};
#[path = "local_mcp/protocol.rs"]
mod protocol;
pub(crate) use self::protocol::AuthenticatedClient;
#[cfg(not(test))]
use self::protocol::{Protocol, ToolCall, ToolExecutor, ToolFailure};
#[cfg(all(not(test), target_os = "windows"))]
use self::protocol::{MAX_TOOL_REQUEST_BYTES, MAX_TOOL_RESULT_BYTES};
#[cfg(not(test))]
#[path = "local_mcp/receipt_decision.rs"]
mod receipt_decision;
#[cfg(not(test))]
use self::receipt_decision::{decide_receipt, ReceiptDecision};
#[path = "local_mcp/task_contract.rs"]
mod task_contract;

#[path = "local_mcp/authorization.rs"]
mod authorization;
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
#[path = "local_mcp/task_settings.rs"]
pub(crate) mod task_settings;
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

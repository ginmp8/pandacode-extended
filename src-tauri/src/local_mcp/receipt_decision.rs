//! Durable receipt decisions independent of storage.
use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
pub enum ReceiptDecision {
    Claim,
    Replay(Value),
    Pending,
    Conflict,
}

pub fn decide_receipt(
    requested_hash: &str,
    existing: Option<(&str, &str, Option<&str>)>,
) -> Result<ReceiptDecision, String> {
    let Some((payload_hash, state, result)) = existing else {
        return Ok(ReceiptDecision::Claim);
    };
    if payload_hash != requested_hash {
        return Ok(ReceiptDecision::Conflict);
    }
    match state {
        "complete" => Ok(ReceiptDecision::Replay(
            serde_json::from_str(result.ok_or("Completed receipt has no stored result.")?)
                .map_err(|error| error.to_string())?,
        )),
        "pending" => Ok(ReceiptDecision::Pending),
        _ => Err("Receipt state is invalid.".into()),
    }
}

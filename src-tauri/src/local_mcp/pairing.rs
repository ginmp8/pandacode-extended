//! Credential verification for a desktop-owner pairing, not a transport or a grant.
//!
//! Persist the identifier, verifier and revocation flag, not the credential.
//! Bind grants and receipts to the verified identifier. Look up the current
//! record again at each admission; a cached identity alone is not authority.

#[cfg(any(target_os = "windows", test))]
use super::AuthenticatedClient;
#[cfg(any(target_os = "windows", test))]
use hmac::{Hmac, Mac};
#[cfg(any(target_os = "windows", test))]
use sha2::Sha256;
#[cfg(any(target_os = "windows", test))]
use uuid::Uuid;

#[path = "pairing/store.rs"]
pub mod store;

pub(super) const ID_PREFIX: &str = "paired-v1:";
#[cfg(any(target_os = "windows", test))]
const PROOF_DOMAIN: &[u8] = b"PandaCode local MCP pairing verifier v1\0";

/// A record produced by trusted desktop code, never by MCP request arguments.
#[cfg(any(target_os = "windows", test))]
pub struct Pairing {
    id: String,
    verifier: [u8; 32],
    revoked: bool,
}

#[cfg(any(target_os = "windows", test))]
impl Pairing {
    /// Issue an independent credential for one client. Deliver the credential
    /// once through the trusted pairing flow; do not log it.
    #[cfg(any(target_os = "windows", test))]
    pub fn issue() -> (Self, String) {
        let id = format!("{ID_PREFIX}{}", Uuid::new_v4().simple());
        // Two independent v4 UUIDs supply 244 random bits. They are not derived
        // from the persisted identifier or a device/adapter fingerprint.
        let credential = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
        let verifier = proof_mac(&id, &credential).finalize().into_bytes().into();
        (
            Self {
                id,
                verifier,
                revoked: false,
            },
            credential,
        )
    }

    /// Rehydrate the current trusted record, including any revocation.
    pub fn restore(id: &str, verifier: [u8; 32], revoked: bool) -> Option<Self> {
        if !is_lower_hex(id.strip_prefix(ID_PREFIX)?, 32) {
            return None;
        }
        Some(Self {
            id: id.into(),
            verifier,
            revoked,
        })
    }

    #[cfg(any(target_os = "windows", test))]
    pub fn id(&self) -> &str {
        &self.id
    }

    #[cfg(any(target_os = "windows", test))]
    pub fn verifier(&self) -> [u8; 32] {
        self.verifier
    }

    #[cfg(test)]
    pub fn is_revoked(&self) -> bool {
        self.revoked
    }

    #[cfg(test)]
    pub fn revoke(&mut self) {
        self.revoked = true;
    }

    pub fn authenticate(&self, credential: &str) -> Option<AuthenticatedClient> {
        if self.revoked || !is_lower_hex(credential, 64) {
            return None;
        }
        proof_mac(&self.id, credential)
            .verify_slice(&self.verifier)
            .ok()?;
        Some(AuthenticatedClient {
            id: self.id.clone(),
        })
    }
}

#[cfg(any(target_os = "windows", test))]
fn proof_mac(id: &str, credential: &str) -> Hmac<Sha256> {
    let mut mac = Hmac::<Sha256>::new_from_slice(credential.as_bytes())
        .expect("HMAC accepts keys of any size");
    mac.update(PROOF_DOMAIN);
    mac.update(id.as_bytes());
    mac
}

fn is_lower_hex(value: &str, length: usize) -> bool {
    value.len() == length
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[cfg(test)]
#[path = "pairing/tests.rs"]
mod tests;

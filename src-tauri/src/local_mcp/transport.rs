//! Windows named-pipe transport and the host identity policy shared with unit tests.

use sha2::{Digest, Sha256};
use std::path::Path;

#[cfg(not(test))]
#[path = "transport/native.rs"]
mod native;
#[cfg(not(test))]
pub(crate) use native::{create_server, identify_pipe_client, pipe_name, verify_pipe_server};

fn ambiguous_host(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return true;
    };
    matches!(
        name.to_ascii_lowercase().as_str(),
        "cmd.exe"
            | "powershell.exe"
            | "pwsh.exe"
            | "wscript.exe"
            | "cscript.exe"
            | "rundll32.exe"
            | "node.exe"
            | "nodejs.exe"
            | "bun.exe"
            | "deno.exe"
            | "python.exe"
            | "pythonw.exe"
            | "npm.exe"
            | "npx.exe"
            | "yarn.exe"
            | "pnpm.exe"
            | "corepack.exe"
    )
}

fn derive_client_id(sid: &[u8], image_path: &Path, image_digest: &[u8]) -> String {
    let mut identity = Sha256::new();
    identity.update(b"pandacode-local-mcp-client-v1\0");
    identity.update(sid);
    identity.update([0]);
    identity.update(image_path.to_string_lossy().to_ascii_lowercase().as_bytes());
    identity.update([0]);
    identity.update(image_digest);
    format!("win:v1:{}", sha_hex(&identity.finalize()))
}

fn sha_hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut result = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        result.push(DIGITS[(byte >> 4) as usize] as char);
        result.push(DIGITS[(byte & 0x0f) as usize] as char);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_identity_uses_account_path_and_image_digest() {
        let path = Path::new(r"C:\Apps\Host\host.exe");
        let id = derive_client_id(b"sid", path, b"image");
        assert!(id.starts_with("win:v1:"));
        assert_eq!(id.len(), 71);
        assert_ne!(id, derive_client_id(b"other-sid", path, b"image"));
        assert_ne!(
            id,
            derive_client_id(b"sid", Path::new(r"C:\Other\host.exe"), b"image")
        );
        assert_ne!(id, derive_client_id(b"sid", path, b"updated-image"));
    }

    #[test]
    fn generic_parent_launchers_are_rejected() {
        assert!(ambiguous_host(Path::new(r"C:\Windows\System32\cmd.exe")));
        assert!(ambiguous_host(Path::new(r"C:\Program Files\node.exe")));
        assert!(!ambiguous_host(Path::new(r"C:\Apps\Claude\claude.exe")));
    }
}

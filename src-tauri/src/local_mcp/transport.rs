use sha2::{Digest, Sha256};
use std::{
    ffi::OsString,
    fs::File,
    io::{self, Read},
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
    },
    path::{Path, PathBuf},
    ptr, slice,
};
use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
use windows::{
    core::{PCWSTR, PWSTR},
    Win32::{
        Foundation::{CloseHandle, LocalFree, FILETIME, HANDLE, HLOCAL},
        Security::Authorization::{
            ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
        },
        Security::{
            GetLengthSid, GetTokenInformation, TokenUser, SECURITY_ATTRIBUTES, TOKEN_QUERY,
            TOKEN_USER,
        },
        System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
                TH32CS_SNAPPROCESS,
            },
            Pipes::{GetNamedPipeClientProcessId, GetNamedPipeServerProcessId},
            Threading::{
                GetCurrentProcess, GetProcessTimes, OpenProcess, OpenProcessToken,
                QueryFullProcessImageNameW, PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION,
            },
        },
    },
};

const ADAPTER_NAME: &str = "pandacode-mcp.exe";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClientIdentity {
    pub id: String,
    pub display_name: String,
}

pub fn pipe_name() -> io::Result<String> {
    let sid = current_user_sid_bytes()?;
    Ok(format!(
        r"\\.\pipe\pandacode-local-mcp-v1-{}",
        sha_hex(&sid)
    ))
}

pub fn create_server(options: &ServerOptions, name: &str) -> io::Result<NamedPipeServer> {
    let sid = current_user_sid_text()?;
    let sddl = format!("D:P(A;;GA;;;{sid})");
    let sddl_w: Vec<u16> = OsString::from(sddl).encode_wide().chain(Some(0)).collect();
    let mut descriptor = windows::Win32::Security::PSECURITY_DESCRIPTOR(ptr::null_mut());
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            PCWSTR(sddl_w.as_ptr()),
            1,
            &mut descriptor,
            None,
        )
        .map_err(win_error)?;
    }
    let mut attributes = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0,
        bInheritHandle: false.into(),
    };
    let result = unsafe {
        options.create_with_security_attributes_raw(name, &mut attributes as *mut _ as *mut _)
    };
    unsafe {
        let _ = LocalFree(Some(HLOCAL(descriptor.0)));
    }
    result
}

pub fn identify_pipe_client(pipe: HANDLE, app_executable: &Path) -> io::Result<ClientIdentity> {
    let mut adapter_pid = 0u32;
    unsafe {
        GetNamedPipeClientProcessId(pipe, &mut adapter_pid).map_err(win_error)?;
    }
    if adapter_pid == 0 {
        return Err(permission(
            "The named pipe did not report an adapter process.",
        ));
    }

    let adapter = open_process(adapter_pid)?;
    let (parent_pid, adapter_created) = process_parent_and_created(adapter_pid, adapter.0)?;
    if parent_pid == 0 || parent_pid == adapter_pid {
        return Err(permission(
            "The stdio adapter has no usable host parent process.",
        ));
    }
    let host = open_process(parent_pid)?;
    let host_created = process_created(host.0)?;
    if host_created >= adapter_created {
        return Err(permission(
            "The host process could not be tied to this adapter launch.",
        ));
    }

    let adapter_path = process_image(adapter.0)?;
    let expected_adapter = app_executable
        .parent()
        .ok_or_else(|| permission("The PandaCode executable directory is unavailable."))?
        .join(ADAPTER_NAME);
    let actual_adapter = std::fs::canonicalize(adapter_path).map_err(|_| {
        permission("The connected process is not the installed PandaCode MCP adapter.")
    })?;
    let expected_adapter = std::fs::canonicalize(expected_adapter)
        .map_err(|_| permission("The installed PandaCode MCP adapter is unavailable."))?;
    if !same_windows_path(&actual_adapter, &expected_adapter) {
        return Err(permission(
            "The connected process is not the installed PandaCode MCP adapter.",
        ));
    }

    let host_path = process_image(host.0)?;
    if ambiguous_host(&host_path) {
        return Err(permission("The adapter's direct parent is a generic launcher, so the host client cannot be identified safely."));
    }
    let service_sid = current_user_sid_bytes()?;
    let host_sid = process_user_sid(host.0)?;
    if service_sid != host_sid {
        return Err(permission(
            "The host client is running under a different Windows account.",
        ));
    }
    let host_path = std::fs::canonicalize(&host_path)
        .map_err(|_| permission("The host executable path is unavailable."))?;
    let image_digest = hash_file(&host_path)?;
    let id = derive_client_id(&service_sid, &host_path, &image_digest);
    let display_name = host_path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Windows host".into());
    Ok(ClientIdentity { id, display_name })
}

/// Authenticate the server before the adapter forwards any bearer proof.
pub fn verify_pipe_server(pipe: HANDLE) -> io::Result<()> {
    let mut pid = 0u32;
    unsafe { GetNamedPipeServerProcessId(pipe, &mut pid).map_err(win_error)?; }
    let process = open_process(pid)?;
    let adapter = std::env::current_exe()?.canonicalize()?;
    let desktop = adapter.with_file_name("pandacode.exe").canonicalize()?;
    let actual = process_image(process.0)?.canonicalize()?;
    if !same_windows_path(&desktop, &actual)
        || current_user_sid_bytes()? != process_user_sid(process.0)?
    {
        return Err(permission("PandaCode named pipe server identity mismatch."));
    }
    Ok(())
}

pub fn current_user_sid_bytes() -> io::Result<Vec<u8>> {
    let process = unsafe { GetCurrentProcess() };
    let mut token = HANDLE(ptr::null_mut());
    unsafe {
        OpenProcessToken(process, TOKEN_QUERY, &mut token).map_err(win_error)?;
    }
    let result = token_sid_bytes(token);
    unsafe {
        let _ = CloseHandle(token);
    }
    result
}

fn process_user_sid(process: HANDLE) -> io::Result<Vec<u8>> {
    let mut token = HANDLE(ptr::null_mut());
    unsafe {
        OpenProcessToken(process, TOKEN_QUERY, &mut token).map_err(win_error)?;
    }
    let result = token_sid_bytes(token);
    unsafe {
        let _ = CloseHandle(token);
    }
    result
}

fn token_sid_bytes(token: HANDLE) -> io::Result<Vec<u8>> {
    let mut size = 0u32;
    let _ = unsafe { GetTokenInformation(token, TokenUser, None, 0, &mut size) };
    if size < std::mem::size_of::<TOKEN_USER>() as u32 || size > 64 * 1024 {
        return Err(permission("Windows did not provide a valid user identity."));
    }
    let mut buffer = vec![0usize; (size as usize).div_ceil(std::mem::size_of::<usize>())];
    unsafe {
        GetTokenInformation(
            token,
            TokenUser,
            Some(buffer.as_mut_ptr().cast()),
            size,
            &mut size,
        )
        .map_err(win_error)?;
        let user = &*(buffer.as_ptr().cast::<TOKEN_USER>());
        let sid = user.User.Sid;
        let sid_len = GetLengthSid(sid) as usize;
        if sid_len == 0 || sid_len > size as usize {
            return Err(permission("Windows did not provide a valid user identity."));
        }
        Ok(slice::from_raw_parts(sid.0.cast::<u8>(), sid_len).to_vec())
    }
}

fn current_user_sid_text() -> io::Result<String> {
    let process = unsafe { GetCurrentProcess() };
    let mut token = HANDLE(ptr::null_mut());
    unsafe {
        OpenProcessToken(process, TOKEN_QUERY, &mut token).map_err(win_error)?;
    }
    let result = token_sid_text(token);
    unsafe {
        let _ = CloseHandle(token);
    }
    result
}

fn token_sid_text(token: HANDLE) -> io::Result<String> {
    let mut size = 0u32;
    let _ = unsafe { GetTokenInformation(token, TokenUser, None, 0, &mut size) };
    if size < std::mem::size_of::<TOKEN_USER>() as u32 || size > 64 * 1024 {
        return Err(permission("Windows did not provide a valid user identity."));
    }
    let mut buffer = vec![0usize; (size as usize).div_ceil(std::mem::size_of::<usize>())];
    unsafe {
        GetTokenInformation(
            token,
            TokenUser,
            Some(buffer.as_mut_ptr().cast()),
            size,
            &mut size,
        )
        .map_err(win_error)?;
        let user = &*(buffer.as_ptr().cast::<TOKEN_USER>());
        let mut text = PWSTR::null();
        ConvertSidToStringSidW(user.User.Sid, &mut text).map_err(win_error)?;
        if text.0.is_null() {
            return Err(permission("Windows did not provide a valid user identity."));
        }
        let mut length = 0usize;
        while *text.0.add(length) != 0 {
            length += 1;
        }
        let result = String::from_utf16_lossy(slice::from_raw_parts(text.0, length));
        let _ = LocalFree(Some(HLOCAL(text.0.cast())));
        Ok(result)
    }
}

fn open_process(pid: u32) -> io::Result<OwnedHandle> {
    unsafe {
        OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)
            .map(OwnedHandle)
            .map_err(win_error)
    }
}

fn process_parent_and_created(pid: u32, process: HANDLE) -> io::Result<(u32, u64)> {
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).map_err(win_error)? };
    let result = unsafe {
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut found = None;
        if Process32FirstW(snapshot, &mut entry).is_ok() {
            loop {
                if entry.th32ProcessID == pid {
                    found = Some(entry.th32ParentProcessID);
                    break;
                }
                if Process32NextW(snapshot, &mut entry).is_err() {
                    break;
                }
            }
        }
        found.ok_or_else(|| permission("Windows could not verify the adapter's parent process."))
    };
    unsafe {
        let _ = CloseHandle(snapshot);
    }
    let parent_pid = result?;
    Ok((parent_pid, process_created(process)?))
}

fn process_created(process: HANDLE) -> io::Result<u64> {
    let mut created = FILETIME::default();
    let mut exited = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    unsafe {
        GetProcessTimes(process, &mut created, &mut exited, &mut kernel, &mut user)
            .map_err(win_error)?;
    }
    Ok(((created.dwHighDateTime as u64) << 32) | created.dwLowDateTime as u64)
}

fn process_image(process: HANDLE) -> io::Result<PathBuf> {
    let mut buffer = vec![0u16; 32_768];
    let mut length = buffer.len() as u32;
    unsafe {
        QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_FORMAT(0),
            PWSTR(buffer.as_mut_ptr()),
            &mut length,
        )
        .map_err(win_error)?;
    }
    buffer.truncate(length as usize);
    Ok(PathBuf::from(OsString::from_wide(&buffer)))
}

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

fn same_windows_path(left: &Path, right: &Path) -> bool {
    left.to_string_lossy()
        .eq_ignore_ascii_case(&right.to_string_lossy())
}

fn hash_file(path: &Path) -> io::Result<Vec<u8>> {
    let mut file = File::open(path)?;
    let mut digest = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        digest.update(&buffer[..read]);
    }
    Ok(digest.finalize().to_vec())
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

struct OwnedHandle(HANDLE);

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn win_error(error: windows::core::Error) -> io::Error {
    io::Error::other(error.to_string())
}

fn permission(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, message)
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

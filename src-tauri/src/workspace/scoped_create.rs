//! Desktop-only no-clobber file creation. Windows directory handles are pinned
//! without delete sharing throughout the operation. Derived from the native
//! scoped filesystem implementation at 4bdf73af50c4d4724e3dd62099b3804fffe4e491.
//! Other platforms fail closed until their containment guarantees are proven.

use std::path::Path;
#[cfg(windows)]
use std::{fs::{self, File}, io::{Read, Write}};
#[cfg(windows)]
use sha2::{Digest, Sha256};

pub(crate) const MAX_CONTENT_BYTES: usize = 1024 * 1024;

fn scoped_write_parts(value: &str) -> Result<Vec<&str>, String> {
    if value.is_empty() || value.len() > 1024 {
        return Err("Provide one bounded exact project-relative new-file path.".into());
    }
    let parts: Vec<_> = value.split('/').collect();
    for part in &parts {
        let stem = part.split('.').next().unwrap_or_default().to_ascii_uppercase();
        if part.is_empty() || part.starts_with('.') || part.ends_with('.') || part.len() > 128
            || !part.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
            || matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            || ((stem.starts_with("COM") || stem.starts_with("LPT"))
                && stem.len() == 4 && stem.as_bytes()[3].is_ascii_digit())
        {
            return Err("Use ordinary ASCII project-relative file and directory names; aliases, device names, hidden paths and traversal are denied.".into());
        }
    }
    Ok(parts)
}

pub(crate) fn inspect(root: &Path, path: &str, must_be_absent: bool) -> Result<String, String> {
    scoped_write_parts(path)?;
    #[cfg(windows)]
    {
        let target = resolve_scoped_write_target(root, path, true, None)?;
        if must_be_absent && target.existing.is_some() {
            return Err("Only a new file may be authorized; replacement denied.".into());
        }
        Ok(target.anchor)
    }
    #[cfg(not(windows))]
    {
        let _ = (root, must_be_absent);
        Err("Scoped file creation is unavailable on this platform.".into())
    }
}

pub(crate) fn create(root: &Path, path: &str, anchor: &str, content: &str) -> Result<(), String> {
    scoped_write_parts(path)?;
    if content.len() > MAX_CONTENT_BYTES || content.contains('\0') {
        return Err("Scoped file creation requires bounded UTF-8 text.".into());
    }
    #[cfg(windows)]
    {
        let target = resolve_scoped_write_target(root, path, true, Some(anchor))?;
        if target.anchor != anchor || target.existing.is_some() {
            return Err("Authorized checkout or destination changed; creation denied.".into());
        }
        write_scoped_text_at(target, content)
    }
    #[cfg(not(windows))]
    {
        let _ = (root, anchor);
        Err("Scoped file creation is unavailable on this platform.".into())
    }
}

/// Current bytes only; never proves who installed them or settles a receipt.
pub(crate) fn observe(root: &Path, path: &str, anchor: &str, digest: &str) -> Result<&'static str, String> {
    scoped_write_parts(path)?;
    #[cfg(windows)]
    {
        let target = resolve_scoped_write_target(root, path, false, Some(anchor))?;
        if target.anchor != anchor { return Ok("anchor_changed"); }
        let Some(file) = target.existing else { return Ok("missing"); };
        let mut bytes = Vec::new();
        file.take((MAX_CONTENT_BYTES + 1) as u64).read_to_end(&mut bytes)
            .map_err(|error| error.to_string())?;
        Ok(if bytes.len() <= MAX_CONTENT_BYTES && format!("{:x}", Sha256::digest(&bytes)) == digest {
            "matching_bytes"
        } else { "different_bytes" })
    }
    #[cfg(not(windows))]
    {
        let _ = (root, anchor, digest);
        Err("Scoped filesystem observation is unsupported on this platform.".into())
    }
}

pub(crate) fn matches(root: &Path, path: &str, anchor: &str, digest: &str) -> Result<bool, String> {
    scoped_write_parts(path)?;
    #[cfg(windows)]
    {
        Ok(observe(root, path, anchor, digest)? == "matching_bytes")
    }
    #[cfg(not(windows))]
    {
        let _ = (root, anchor, digest);
        Ok(false)
    }
}

#[cfg(windows)]
fn directory_identity(file: &File) -> Result<String, String> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::{Foundation::HANDLE, Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    }};
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }
        .map_err(|error| error.to_string())?;
    Ok(format!("{:08x}/{:08x}{:08x}", info.dwVolumeSerialNumber, info.nFileIndexHigh, info.nFileIndexLow))
}

#[cfg(windows)]
struct ScopedWriteTarget {
    directories: Vec<File>,
    name: Vec<u16>,
    existing: Option<File>,
    anchor: String,
}

#[cfg(windows)]
fn windows_file_attributes(file: &File) -> Result<u32, String> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{
            GetFileInformationByHandleEx, FILE_ATTRIBUTE_TAG_INFO, FileAttributeTagInfo,
        },
    };

    let mut info = FILE_ATTRIBUTE_TAG_INFO::default();
    unsafe {
        GetFileInformationByHandleEx(
            HANDLE(file.as_raw_handle()),
            FileAttributeTagInfo,
            (&mut info as *mut FILE_ATTRIBUTE_TAG_INFO).cast(),
            std::mem::size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32,
        )
    }
    .map_err(|error| error.to_string())?;
    Ok(info.FileAttributes)
}

#[cfg(windows)]
fn nt_status_message(status: i32) -> String {
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn RtlNtStatusToDosError(status: i32) -> u32;
    }
    let error = unsafe { RtlNtStatusToDosError(status) };
    std::io::Error::from_raw_os_error(error as i32).to_string()
}

#[cfg(windows)]
fn nt_open_relative(
    parent: windows::Win32::Foundation::HANDLE,
    name: &std::ffi::OsStr,
    desired_access: u32,
    share_access: u32,
    disposition: u32,
    options: u32,
    attributes: u32,
) -> Result<File, i32> {
    use std::{
        ffi::c_void,
        os::windows::{ffi::OsStrExt, io::FromRawHandle},
    };
    use windows::{
        core::PWSTR,
        Win32::Foundation::{HANDLE, UNICODE_STRING},
    };

    #[repr(C)]
    struct ObjectAttributes {
        length: u32,
        root_directory: HANDLE,
        object_name: *mut UNICODE_STRING,
        attributes: u32,
        security_descriptor: *mut c_void,
        security_quality_of_service: *mut c_void,
    }
    #[repr(C)]
    struct IoStatusBlock {
        status: i32,
        information: usize,
    }
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtCreateFile(
            file_handle: *mut HANDLE,
            desired_access: u32,
            object_attributes: *mut ObjectAttributes,
            io_status_block: *mut IoStatusBlock,
            allocation_size: *const i64,
            file_attributes: u32,
            share_access: u32,
            create_disposition: u32,
            create_options: u32,
            ea_buffer: *mut c_void,
            ea_length: u32,
        ) -> windows::Win32::Foundation::NTSTATUS;
    }

    let mut wide = name.encode_wide().collect::<Vec<_>>();
    let byte_length = wide.len().checked_mul(2).filter(|n| *n <= u16::MAX as usize)
        .ok_or(0xC000000Du32 as i32)?;
    if byte_length == 0 {
        return Err(0xC000000Du32 as i32);
    }
    let mut object_name = UNICODE_STRING {
        Length: byte_length as u16,
        MaximumLength: byte_length as u16,
        Buffer: PWSTR(wide.as_mut_ptr()),
    };
    let mut object_attributes = ObjectAttributes {
        length: std::mem::size_of::<ObjectAttributes>() as u32,
        root_directory: parent,
        object_name: &mut object_name,
        attributes: 0x40, // OBJ_CASE_INSENSITIVE; every name passed here is one component.
        security_descriptor: std::ptr::null_mut(),
        security_quality_of_service: std::ptr::null_mut(),
    };
    let mut io_status = IoStatusBlock { status: 0, information: 0 };
    let mut handle = HANDLE::default();
    let status = unsafe {
        NtCreateFile(
            &mut handle,
            desired_access,
            &mut object_attributes,
            &mut io_status,
            std::ptr::null(),
            attributes,
            share_access,
            disposition,
            options,
            std::ptr::null_mut(),
            0,
        )
    };
    if status.0 < 0 {
        return Err(status.0);
    }
    if handle.0.is_null() || handle.0 as isize == -1 {
        return Err(0xC0000001u32 as i32);
    }
    Ok(unsafe { File::from_raw_handle(handle.0) })
}

#[cfg(windows)]
fn windows_directory_child(
    parent: &File,
    name: &std::ffi::OsStr,
    allow_add_file: bool,
) -> Result<File, String> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT},
    };

    // NtCreateFile's documented relative-name form keeps each lookup anchored
    // to its parent handle. FILE_OPEN_REPARSE_POINT opens a reparse point
    // itself; the handle is rejected below before it can become a RootDirectory.
    let child = nt_open_relative(
        HANDLE(parent.as_raw_handle()),
        name,
        0x0010_00A1 | if allow_add_file { 0x2 } else { 0 }, // traversal rights; destination parent also gets FILE_ADD_FILE
        0x3,         // read/write sharing, deliberately no FILE_SHARE_DELETE
        1,           // FILE_OPEN
        0x0020_0020, // FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT
        0,
    )
    .map_err(|status| format!("Could not open scoped parent directory: {}", nt_status_message(status)))?;
    let attributes = windows_file_attributes(&child)?;
    if attributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return Err("Scoped writes cannot follow reparse points".into());
    }
    if attributes & FILE_ATTRIBUTE_DIRECTORY.0 == 0 {
        return Err("Scoped write parent is not a directory".into());
    }
    Ok(child)
}

#[cfg(windows)]
fn resolve_scoped_write_target(root: &Path, value: &str, write_access: bool, expected_anchor: Option<&str>) -> Result<ScopedWriteTarget, String> {
    use std::{
        ffi::OsStr,
        os::windows::{ffi::OsStrExt, io::{AsRawHandle, FromRawHandle}},
        path::{Component, Prefix},
    };
    use windows::{
        core::PCWSTR,
        Win32::{
            Foundation::HANDLE,
            Storage::FileSystem::{
                CreateFileW, GetDriveTypeW, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
                FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_MODE, OPEN_EXISTING,
            },
        },
    };

    let parts = scoped_write_parts(value)?;
    let canonical_root = fs::canonicalize(root).map_err(|error| error.to_string())?;
    if canonical_root.as_path() != root {
        return Err("Scoped writes require the canonical project root".into());
    }
    let mut components = canonical_root.components();
    let prefix = match components.next() {
        Some(Component::Prefix(prefix)) => prefix,
        _ => return Err("Windows scoped writes require a local drive project root".into()),
    };
    let drive = match prefix.kind() {
        Prefix::Disk(drive) | Prefix::VerbatimDisk(drive) => drive,
        _ => return Err("Windows scoped writes require a local drive project root".into()),
    };
    if !matches!(components.next(), Some(Component::RootDir)) {
        return Err("Windows scoped writes require a rooted project path".into());
    }
    let project_names = components
        .map(|component| match component {
            Component::Normal(name) => Ok(name.to_os_string()),
            _ => Err("Windows project root has an unsupported path component".to_string()),
        })
        .collect::<Result<Vec<_>, _>>()?;
    let parent_parts = &parts[..parts.len() - 1];

    let volume_root = prefix.as_os_str().to_os_string();
    let mut volume_root = volume_root;
    volume_root.push("\\");
    let volume_root_wide = volume_root.encode_wide().chain(Some(0)).collect::<Vec<_>>();
    let drive_root = format!("{}:\\", char::from(drive))
        .encode_utf16()
        .chain(Some(0))
        .collect::<Vec<_>>();
    let drive_type = unsafe { GetDriveTypeW(PCWSTR(drive_root.as_ptr())) };
    if !matches!(drive_type, 2 | 3 | 6) {
        return Err("Windows scoped writes require a local fixed, removable, or RAM drive".into());
    }

    let root_handle = unsafe {
        CreateFileW(
            PCWSTR(volume_root_wide.as_ptr()),
            0x80 | 0x20 | if write_access && project_names.is_empty() && parent_parts.is_empty() { 0x2 } else { 0 }, // FILE_READ_ATTRIBUTES | FILE_TRAVERSE; FILE_ADD_FILE only for a drive-root target
            FILE_SHARE_MODE(0x3), // read/write sharing, deliberately no delete sharing
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0x0200_0000 | 0x0020_0000), // BACKUP_SEMANTICS | OPEN_REPARSE_POINT
            None,
        )
    }
    .map_err(|error| error.to_string())?;
    let root_directory = unsafe { File::from_raw_handle(root_handle.0) };
    let root_attributes = windows_file_attributes(&root_directory)?;
    if root_attributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
        || root_attributes & FILE_ATTRIBUTE_DIRECTORY.0 == 0
    {
        return Err("Windows volume root is not a plain directory".into());
    }
    let mut directories = vec![root_directory];

    for (index, name) in project_names.iter().enumerate() {
        let add_file = write_access && parent_parts.is_empty() && index + 1 == project_names.len();
        let child = windows_directory_child(directories.last().unwrap(), name, add_file)?;
        directories.push(child);
    }
    for (index, part) in parent_parts.iter().enumerate() {
        let add_file = write_access && index + 1 == parent_parts.len();
        let child = windows_directory_child(directories.last().unwrap(), OsStr::new(part), add_file)?;
        directories.push(child);
    }

    let anchor = format!("{}:{}", directory_identity(&directories[project_names.len()])?, directory_identity(directories.last().unwrap())?);
    let name = OsStr::new(parts.last().ok_or("Invalid scoped write path")?)
        .encode_wide().collect::<Vec<_>>();
    // A read-only observation never opens a leaf in a substituted parent.
    if expected_anchor.is_some_and(|expected| expected != anchor) {
        return Ok(ScopedWriteTarget { directories, name, anchor, existing: None });
    }
    let existing = nt_open_relative(
        HANDLE(directories.last().unwrap().as_raw_handle()),
        OsStr::new(parts.last().unwrap()),
        0x0012_0081, // SYNCHRONIZE | READ_CONTROL | FILE_READ_ATTRIBUTES | FILE_READ_DATA
        0x1, // share reads only; pin the leaf while verifying bytes
        1,   // FILE_OPEN
        0x0020_0060, // OPEN_REPARSE_POINT | SYNCHRONOUS_IO_NONALERT | NON_DIRECTORY_FILE
        0,
    );
    let existing = match existing {
        Ok(file) => {
            let attributes = windows_file_attributes(&file)?;
            if attributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
                return Err("Scoped writes cannot follow reparse points".into());
            }
            if attributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0 {
                return Err("Scoped write path is not a regular file".into());
            }
            Some(file)
        }
        Err(status) if matches!(status as u32, 0xC0000034 | 0xC000000F) => None,
        Err(status) => return Err(nt_status_message(status)),
    };

    Ok(ScopedWriteTarget { directories, name, existing, anchor })
}

#[cfg(windows)]
fn create_scoped_temp(parent: &File, name: &std::ffi::OsStr) -> Result<File, String> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;

    // Protect the exact staged bytes and prevent data reads by other handles
    // until the no-clobber install has finished. Denying delete sharing alone
    // did not prevent a second writer from altering the staging file.
    nt_open_relative(
        HANDLE(parent.as_raw_handle()),
        name,
        0x0011_0082, // DELETE | SYNCHRONIZE | FILE_READ_ATTRIBUTES | FILE_WRITE_DATA
        0, // exclusive data access; no read, write or delete sharing
        2, // FILE_CREATE; collisions fail closed
        0x0020_0060, // OPEN_REPARSE_POINT | SYNCHRONOUS_IO_NONALERT | NON_DIRECTORY_FILE
        0x80, // FILE_ATTRIBUTE_NORMAL
    )
    .map_err(|status| format!("Could not create scoped temporary file: {}", nt_status_message(status)))
}

#[cfg(windows)]
fn write_scoped_text_at(target: ScopedWriteTarget, text: &str) -> Result<(), String> {
    use std::{
        ffi::OsStr,
        os::windows::io::AsRawHandle,
    };
    use windows::Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{FILE_RENAME_INFO, FILE_RENAME_INFO_0},
    };

    let parent = target.directories.last().ok_or("Invalid scoped write path")?;
    let temp_name = format!(".pandacode-write-{}.tmp", crate::storage::id());
    // A newly created file inherits its directory security descriptor.
    let mut file = create_scoped_temp(parent, OsStr::new(&temp_name))?;

    struct TempEntry {
        handle: HANDLE,
        installed: bool,
    }
    impl Drop for TempEntry {
        fn drop(&mut self) {
            if !self.installed {
                use windows::Win32::{
                    Storage::FileSystem::{
                        SetFileInformationByHandle, FILE_DISPOSITION_INFO, FileDispositionInfo,
                    },
                };
                let disposition = FILE_DISPOSITION_INFO { DeleteFile: true };
                unsafe {
                    let _ = SetFileInformationByHandle(
                        self.handle,
                        FileDispositionInfo,
                        (&disposition as *const FILE_DISPOSITION_INFO).cast(),
                        std::mem::size_of::<FILE_DISPOSITION_INFO>() as u32,
                    );
                }
            }
        }
    }

    let mut temp = TempEntry { handle: HANDLE(file.as_raw_handle()), installed: false };
    if target.existing.is_some() { return Err("The authorized new file already exists; replacement denied.".into()); }
    file.write_all(text.as_bytes()).map_err(|error| error.to_string())?;
    file.sync_all().map_err(|error| error.to_string())?;

    let name_bytes = target.name.len().checked_mul(std::mem::size_of::<u16>())
        .filter(|bytes| *bytes <= u32::MAX as usize)
        .ok_or("Scoped write path is too long")?;
    let header_bytes = std::mem::offset_of!(FILE_RENAME_INFO, FileName);
    let buffer_bytes = header_bytes.checked_add(name_bytes)
        .filter(|bytes| *bytes <= u32::MAX as usize)
        .ok_or("Scoped write path is too long")?;
    let mut rename_buffer = vec![0usize; buffer_bytes.div_ceil(std::mem::size_of::<usize>())];
    let rename_info = rename_buffer.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    unsafe {
        std::ptr::addr_of_mut!((*rename_info).Anonymous)
            .write(FILE_RENAME_INFO_0 { ReplaceIfExists: false });
        (*rename_info).RootDirectory = HANDLE(parent.as_raw_handle());
        (*rename_info).FileNameLength = name_bytes as u32;
        std::ptr::copy_nonoverlapping(
            target.name.as_ptr(),
            std::ptr::addr_of_mut!((*rename_info).FileName).cast::<u16>(),
            target.name.len(),
        );
    }
    #[repr(C)]
    struct IoStatusBlock {
        status: i32,
        information: usize,
    }
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtSetInformationFile(
            file_handle: HANDLE,
            io_status_block: *mut IoStatusBlock,
            file_information: *mut std::ffi::c_void,
            length: u32,
            file_information_class: u32,
        ) -> windows::Win32::Foundation::NTSTATUS;
    }
    // No existing target may be replaced, including a concurrent creation.
    drop(target.existing);
    let mut io_status = IoStatusBlock { status: 0, information: 0 };
    let status = unsafe {
        NtSetInformationFile(
            HANDLE(file.as_raw_handle()),
            &mut io_status,
            rename_info.cast(),
            buffer_bytes as u32,
            10, // FileRenameInformation; relative name is anchored at RootDirectory.
        )
    };
    if status.0 < 0 {
        return Err(format!("Could not atomically replace scoped target: {}", nt_status_message(status.0)));
    }
    temp.installed = true;
    Ok(())
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scoped_file_creation_rejects_windows_aliases_and_traversal() {
        for path in ["../out", "dir/../out", ".git/config", "/abs", "C:stream", "dir\\file",
                     "foo.", "foo ", "dir//file", "PROGRA~1/file", "CON.txt", "LPT1", "a/.env"] {
            assert!(scoped_write_parts(path).is_err(), "{path}");
        }
        assert!(scoped_write_parts("src/new_file.rs").is_ok());
    }

    #[cfg(not(windows))]
    #[test]
    fn unsupported_platform_never_creates_a_file() {
        assert!(create(Path::new("."), "new-file.txt", "not-authority", "no").is_err());
    }

    #[cfg(windows)]
    #[test]
    fn pinned_creation_is_no_clobber_and_rejects_replaced_parent() {
        let root = std::env::temp_dir().join(format!("sa-scoped-create-{}", crate::storage::id()));
        fs::create_dir_all(root.join("src")).unwrap();
        let root = root.canonicalize().unwrap();
        let path = "src/new.txt";
        let anchor = inspect(&root, path, true).unwrap();

        // The staging file contains the authorized bytes before installation.
        // A separate data handle must be denied until the native writer closes it.
        // Exercise the same exclusive-open helper used by actual creation.
        {
            use std::os::windows::fs::OpenOptionsExt;
            let target = resolve_scoped_write_target(&root, path, true, Some(&anchor)).unwrap();
            let temp_name = std::ffi::OsStr::new(".pandacode-write-probe.tmp");
            let temp_path = root.join("src").join(temp_name);
            let mut staged = create_scoped_temp(target.directories.last().unwrap(), temp_name).unwrap();
            staged.write_all(b"staged bytes").unwrap();
            staged.sync_all().unwrap();
            let read = fs::OpenOptions::new().read(true).share_mode(7).open(&temp_path);
            assert_eq!(read.unwrap_err().raw_os_error(), Some(32));
            let write = fs::OpenOptions::new().write(true).share_mode(7).open(&temp_path);
            assert_eq!(write.unwrap_err().raw_os_error(), Some(32));
            drop(staged);
            assert_eq!(fs::read(&temp_path).unwrap(), b"staged bytes");
            fs::remove_file(&temp_path).unwrap();
        }

        let digest = format!("{:x}", Sha256::digest(b"first"));
        assert_eq!(observe(&root, path, &anchor, &digest).unwrap(), "missing");
        create(&root, path, &anchor, "first").unwrap();
        assert_eq!(observe(&root, path, &anchor, &digest).unwrap(), "matching_bytes");
        assert_eq!(observe(&root, path, &anchor, &format!("{:x}", Sha256::digest(b"other"))).unwrap(), "different_bytes");
        assert!(create(&root, path, &anchor, "second").is_err());
        assert_eq!(fs::read_to_string(root.join(path)).unwrap(), "first");
        assert!(matches(&root, path, &anchor, &format!("{:x}", Sha256::digest(b"first"))).unwrap());
        fs::rename(root.join("src"), root.join("old")).unwrap();
        fs::create_dir(root.join("src")).unwrap();
        assert_eq!(observe(&root, path, &anchor, &digest).unwrap(), "anchor_changed");
        assert!(create(&root, path, &anchor, "wrong checkout").is_err());
        assert!(!root.join(path).exists());
        // A substituted parent must be rejected before opening its leaf.
        fs::create_dir(root.join(path)).unwrap();
        assert!(!matches(&root, path, &anchor, &digest).unwrap());
        assert_eq!(
            create(&root, path, &anchor, "wrong checkout").unwrap_err(),
            "Authorized checkout or destination changed; creation denied."
        );
        assert!(root.join(path).is_dir());
        fs::remove_dir_all(root).unwrap();
    }
}

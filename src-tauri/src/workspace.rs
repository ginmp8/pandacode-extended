use serde::Serialize;
mod file_search;
mod text_search;
mod explorer;
pub use explorer::{file_stamp, manage_entry, openable_file, write_file};
pub use file_search::search_files;
pub use text_search::{search_text, search_text_for_phone, TextSearchResult};
/// Build output and version-control folders that no listing should walk into.
pub(crate) fn excluded_entry(name: &str, directory: bool) -> bool {
    file_search::excluded(std::ffi::OsStr::new(name), directory)
}
use std::{
    collections::{BinaryHeap, HashMap},
    fs::{self, File},
    io::{Read, Write},
    path::{Component, Path, PathBuf},
    process::{Command, ExitStatus, Stdio},
    sync::{mpsc, Mutex, OnceLock},
    thread,
    time::{Duration, Instant},
};

#[cfg(unix)]
use std::os::unix::process::CommandExt;
#[cfg(windows)]
use std::os::windows::process::CommandExt;

const FILE_LIMIT: usize = 128 * 1024;
const DIFF_LIMIT: usize = 256 * 1024;
const STATUS_LIMIT: usize = 1024 * 1024;
const FILE_COUNT_LIMIT: usize = 5000;
const TRUNCATED: &str = "\n\n[Preview truncated at 256 KiB]\n";

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitFile {
    pub path: String,
    pub index: String,
    pub working: String,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitStatus {
    pub branch: String,
    pub files: Vec<GitFile>,
    pub is_repo: bool,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
}

#[derive(Debug)]
enum PathError {
    Rejected(&'static str),
    Io(std::io::Error),
}
impl std::fmt::Display for PathError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Rejected(message) => f.write_str(message),
            Self::Io(error) => error.fmt(f),
        }
    }
}

fn scoped_path(root: &Path, value: &str) -> Result<PathBuf, String> {
    resolve_scoped_path(root, value).map_err(|e| e.to_string())
}

/// Resolve a relative project path, checking existing ancestors even for deleted files.
fn resolve_scoped_path(root: &Path, value: &str) -> Result<PathBuf, PathError> {
    if value.is_empty() || value.len() > 4096 || value.contains('\0') {
        return Err(PathError::Rejected("Invalid project path"));
    }
    let relative = Path::new(value);
    for part in relative.components() {
        match part {
            Component::Normal(name) if name != ".git" => {}
            Component::CurDir => {}
            _ => return Err(PathError::Rejected("Path must stay inside the project")),
        }
    }
    let candidate = root.join(relative);
    let mut ancestor = candidate.as_path();
    loop {
        match fs::symlink_metadata(ancestor) {
            Ok(_) => {
                let resolved = fs::canonicalize(ancestor).map_err(PathError::Io)?;
                if !resolved.starts_with(root) {
                    return Err(PathError::Rejected("Symlink points outside the project"));
                }
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                ancestor = ancestor
                    .parent()
                    .ok_or(PathError::Rejected("Invalid project path"))?;
            }
            Err(e) => return Err(PathError::Io(e)),
        }
    }
    Ok(candidate)
}

/// Parse a normalized project-relative path for a narrowly-authorized write.
fn scoped_write_parts(value: &str) -> Result<Vec<&str>, String> {
    if value.is_empty() || value.len() > 4096
        || value.chars().any(|c| matches!(c, '\\' | '\0' | ':'))
    {
        return Err("Invalid scoped write path".into());
    }
    let parts = value.split('/').collect::<Vec<_>>();
    if parts.is_empty() || parts.iter().any(|part| {
        part.is_empty() || *part == "." || *part == ".." || part.eq_ignore_ascii_case(".git")
            || part.chars().any(char::is_control)
    }) {
        return Err("Scoped write path must name a file inside the checkout".into());
    }
    Ok(parts)
}

/// True only where the production replacement primitive can keep checkout
/// ancestors pinned against rename/reparse-point substitution for the full
/// atomic replacement. Unix path resolution stays available for validating a
/// proposed grant, but its `renameat` path cannot hold ancestor renames off.
pub(crate) const fn scoped_writes_supported() -> bool {
    cfg!(windows)
}

#[cfg(unix)]
struct ScopedWriteTarget {
    root: File,
    root_path: PathBuf,
    parent_parts: Vec<std::ffi::CString>,
    parent: File,
    name: std::ffi::CString,
    #[cfg(test)]
    existing_mode: Option<libc::mode_t>,
}

#[cfg(unix)]
fn open_scoped_child_directory(parent: &File, name: &std::ffi::CString) -> Result<File, String> {
    use std::os::fd::{AsRawFd, FromRawFd};

    let child = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            name.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if child < 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    Ok(unsafe { File::from_raw_fd(child) })
}

#[cfg(unix)]
fn open_scoped_root(root: &Path) -> Result<File, String> {
    use std::{
        ffi::CString,
        os::{fd::FromRawFd, unix::ffi::OsStrExt},
    };

    let root_handle = CString::new("/").map_err(|error| error.to_string())?;
    let fd = unsafe {
        libc::open(
            root_handle.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let mut directory = unsafe { File::from_raw_fd(fd) };
    for component in root.components() {
        match component {
            Component::RootDir => {}
            Component::Normal(name) => {
                let name = CString::new(name.as_bytes()).map_err(|error| error.to_string())?;
                directory = open_scoped_child_directory(&directory, &name)?;
            }
            _ => return Err("Scoped writes require the canonical project root".into()),
        }
    }
    Ok(directory)
}

#[cfg(unix)]
fn scoped_directory_identity(file: &File) -> Result<(libc::dev_t, libc::ino_t), String> {
    use std::os::fd::AsRawFd;

    let mut metadata = unsafe { std::mem::zeroed::<libc::stat>() };
    if unsafe { libc::fstat(file.as_raw_fd(), &mut metadata) } != 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    Ok((metadata.st_dev, metadata.st_ino))
}

#[cfg(unix)]
fn ensure_scoped_write_target_current(target: &ScopedWriteTarget) -> Result<(), String> {
    use std::os::fd::AsRawFd;

    let current_root = open_scoped_root(&target.root_path)?;
    if scoped_directory_identity(&current_root)? != scoped_directory_identity(&target.root)? {
        return Err("Scoped write project root moved before replacement".into());
    }

    let mut current_parent = target.root.try_clone().map_err(|error| error.to_string())?;
    for component in &target.parent_parts {
        current_parent = open_scoped_child_directory(&current_parent, component)?;
    }
    if scoped_directory_identity(&current_parent)? != scoped_directory_identity(&target.parent)? {
        return Err("Scoped write parent moved before replacement".into());
    }
    let mut metadata = unsafe { std::mem::zeroed::<libc::stat>() };
    if unsafe {
        libc::fstatat(
            target.parent.as_raw_fd(),
            target.name.as_ptr(),
            &mut metadata,
            libc::AT_SYMLINK_NOFOLLOW,
        )
    } != 0
    {
        let error = std::io::Error::last_os_error();
        if error.kind() != std::io::ErrorKind::NotFound {
            return Err(error.to_string());
        }
    } else {
        let kind = metadata.st_mode & libc::S_IFMT;
        if kind == libc::S_IFLNK {
            return Err("Scoped writes cannot follow symlinks".into());
        }
        if kind != libc::S_IFREG {
            return Err("Scoped write path is not a regular file".into());
        }
    }
    Ok(())
}

/// Open each root and target directory component relative to an already-open
/// directory, rejecting symlinks at the moment each component is resolved.
/// The returned parent handle, rather than a reconstructed pathname, is used
/// for the eventual atomic replacement.
#[cfg(unix)]
fn resolve_scoped_write_target(root: &Path, value: &str) -> Result<ScopedWriteTarget, String> {
    use std::{
        ffi::CString,
        os::fd::AsRawFd,
    };

    let parts = scoped_write_parts(value)?;
    let requested_root = root;
    let canonical_root = fs::canonicalize(requested_root).map_err(|e| e.to_string())?;
    if canonical_root.as_path() != requested_root {
        return Err("Scoped writes require the canonical project root".into());
    }

    let root_handle = open_scoped_root(&canonical_root)?;
    let mut directory = root_handle.try_clone().map_err(|error| error.to_string())?;
    let parent_parts = parts[..parts.len() - 1]
        .iter()
        .map(|part| CString::new(*part).map_err(|error| error.to_string()))
        .collect::<Result<Vec<_>, _>>()?;
    for name in &parent_parts {
        directory = open_scoped_child_directory(&directory, name)?;
    }

    let name = CString::new(*parts.last().ok_or("Invalid scoped write path")?)
        .map_err(|e| e.to_string())?;
    let mut metadata = unsafe { std::mem::zeroed::<libc::stat>() };
    let status = unsafe {
        libc::fstatat(
            directory.as_raw_fd(),
            name.as_ptr(),
            &mut metadata,
            libc::AT_SYMLINK_NOFOLLOW,
        )
    };
    let _existing_mode = if status == 0 {
        let kind = metadata.st_mode & libc::S_IFMT;
        if kind == libc::S_IFLNK {
            return Err("Scoped writes cannot follow symlinks".into());
        }
        if kind != libc::S_IFREG {
            return Err("Scoped write path is not a regular file".into());
        }
        Some(metadata.st_mode & 0o777)
    } else {
        let error = std::io::Error::last_os_error();
        if error.kind() == std::io::ErrorKind::NotFound {
            None
        } else {
            return Err(error.to_string());
        }
    };

    Ok(ScopedWriteTarget {
        root: root_handle,
        root_path: canonical_root,
        parent_parts,
        parent: directory,
        name,
        #[cfg(test)]
        existing_mode: _existing_mode,
    })
}

#[cfg(windows)]
struct ScopedWriteTarget {
    directories: Vec<File>,
    name: Vec<u16>,
    existing: Option<File>,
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
struct WindowsSecurityDescriptor(*mut std::ffi::c_void);

#[cfg(windows)]
impl Drop for WindowsSecurityDescriptor {
    fn drop(&mut self) {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn LocalFree(memory: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
        }
        if !self.0.is_null() {
            unsafe { LocalFree(self.0) };
        }
    }
}

#[cfg(windows)]
struct WindowsFileDacl {
    _descriptor: WindowsSecurityDescriptor,
    dacl: *mut std::ffi::c_void,
    protected: bool,
}

#[cfg(windows)]
fn windows_file_dacl(file: &File) -> Result<WindowsFileDacl, String> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;

    const SE_FILE_OBJECT: u32 = 1;
    const DACL_SECURITY_INFORMATION: u32 = 0x0000_0004;
    const SE_DACL_PROTECTED: u16 = 0x1000;

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn GetSecurityInfo(
            handle: HANDLE,
            object_type: u32,
            security_info: u32,
            owner: *mut *mut std::ffi::c_void,
            group: *mut *mut std::ffi::c_void,
            dacl: *mut *mut std::ffi::c_void,
            sacl: *mut *mut std::ffi::c_void,
            security_descriptor: *mut *mut std::ffi::c_void,
        ) -> u32;
        fn GetSecurityDescriptorControl(
            security_descriptor: *mut std::ffi::c_void,
            control: *mut u16,
            revision: *mut u32,
        ) -> i32;
    }

    let mut descriptor = std::ptr::null_mut();
    let mut dacl = std::ptr::null_mut();
    let status = unsafe {
        GetSecurityInfo(
            HANDLE(file.as_raw_handle()),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut dacl,
            std::ptr::null_mut(),
            &mut descriptor,
        )
    };
    if status != 0 {
        return Err(std::io::Error::from_raw_os_error(status as i32).to_string());
    }
    if descriptor.is_null() {
        return Err("Windows returned no security descriptor for the scoped target".into());
    }
    let descriptor = WindowsSecurityDescriptor(descriptor);
    let mut control = 0u16;
    let mut revision = 0u32;
    if unsafe { GetSecurityDescriptorControl(descriptor.0, &mut control, &mut revision) } == 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }

    Ok(WindowsFileDacl {
        _descriptor: descriptor,
        dacl,
        protected: control & SE_DACL_PROTECTED != 0,
    })
}

/// Copy `source`'s DACL to `destination`. `destination` must have READ_CONTROL
/// and WRITE_DAC access; `SetSecurityInfo` rejects the DACL update without both.
#[cfg(windows)]
fn preserve_windows_file_dacl(source: &File, destination: &File) -> Result<(), String> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;

    const SE_FILE_OBJECT: u32 = 1;
    const DACL_SECURITY_INFORMATION: u32 = 0x0000_0004;
    const UNPROTECTED_DACL_SECURITY_INFORMATION: u32 = 0x2000_0000;
    const PROTECTED_DACL_SECURITY_INFORMATION: u32 = 0x8000_0000;

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn SetSecurityInfo(
            handle: HANDLE,
            object_type: u32,
            security_info: u32,
            owner: *mut std::ffi::c_void,
            group: *mut std::ffi::c_void,
            dacl: *mut std::ffi::c_void,
            sacl: *mut std::ffi::c_void,
        ) -> u32;
    }

    let source_dacl = windows_file_dacl(source)?;
    let inheritance = if source_dacl.protected {
        PROTECTED_DACL_SECURITY_INFORMATION
    } else {
        UNPROTECTED_DACL_SECURITY_INFORMATION
    };
    let status = unsafe {
        SetSecurityInfo(
            HANDLE(destination.as_raw_handle()),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | inheritance,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            source_dacl.dacl,
            std::ptr::null_mut(),
        )
    };
    if status != 0 {
        return Err(std::io::Error::from_raw_os_error(status as i32).to_string());
    }
    Ok(())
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
fn resolve_scoped_write_target(root: &Path, value: &str) -> Result<ScopedWriteTarget, String> {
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
            0x80 | 0x20 | if project_names.is_empty() && parent_parts.is_empty() { 0x2 } else { 0 }, // FILE_READ_ATTRIBUTES | FILE_TRAVERSE; FILE_ADD_FILE only for a drive-root target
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
        let add_file = parent_parts.is_empty() && index + 1 == project_names.len();
        let child = windows_directory_child(directories.last().unwrap(), name, add_file)?;
        directories.push(child);
    }
    for (index, part) in parent_parts.iter().enumerate() {
        let add_file = index + 1 == parent_parts.len();
        let child = windows_directory_child(directories.last().unwrap(), OsStr::new(part), add_file)?;
        directories.push(child);
    }

    let name = OsStr::new(parts.last().ok_or("Invalid scoped write path")?)
        .encode_wide().collect::<Vec<_>>();
    let existing = nt_open_relative(
        HANDLE(directories.last().unwrap().as_raw_handle()),
        OsStr::new(parts.last().unwrap()),
        0x0012_0082, // SYNCHRONIZE | READ_CONTROL | FILE_READ_ATTRIBUTES | FILE_WRITE_DATA
        0x7, // share read/write/delete for the leaf while checking it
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

    Ok(ScopedWriteTarget { directories, name, existing })
}

/// On platforms without a handle-relative no-follow replacement primitive,
/// retain path validation for grant creation but never perform a write.
#[cfg(not(any(unix, windows)))]
pub(crate) fn validate_scoped_write_path(root: &Path, value: &str) -> Result<(), String> {
    let parts = scoped_write_parts(value)?;
    let root = fs::canonicalize(root).map_err(|e| e.to_string())?;
    let mut target = root.clone();
    for (index, part) in parts.iter().enumerate() {
        target.push(part);
        match fs::symlink_metadata(&target) {
            Ok(metadata) => {
                if metadata.file_type().is_symlink() {
                    return Err("Scoped writes cannot follow symlinks".into());
                }
                let last = index + 1 == parts.len();
                if (!last && !metadata.is_dir()) || (last && !metadata.is_file()) {
                    return Err("Scoped write path is not a regular file".into());
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                if index + 1 != parts.len() {
                    return Err("Scoped write parent directory does not exist".into());
                }
            }
            Err(error) => return Err(error.to_string()),
        }
    }
    let parent = target.parent().ok_or("Invalid scoped write path")?;
    let parent = fs::canonicalize(parent).map_err(|e| e.to_string())?;
    if !parent.starts_with(&root) {
        return Err("Scoped write path escapes the checkout".into());
    }
    Ok(())
}

#[cfg(unix)]
pub(crate) fn validate_scoped_write_path(root: &Path, value: &str) -> Result<(), String> {
    let target = resolve_scoped_write_target(root, value)?;
    ensure_scoped_write_target_current(&target)
}

#[cfg(windows)]
pub(crate) fn validate_scoped_write_path(root: &Path, value: &str) -> Result<(), String> {
    resolve_scoped_write_target(root, value).map(|_| ())
}

#[cfg(all(unix, test))]
fn write_scoped_text_at(target: ScopedWriteTarget, text: &str) -> Result<(), String> {
    use std::os::fd::{AsRawFd, FromRawFd};

    ensure_scoped_write_target_current(&target)?;

    struct TempEntry<'a> {
        parent: &'a File,
        name: std::ffi::CString,
        installed: bool,
    }
    impl Drop for TempEntry<'_> {
        fn drop(&mut self) {
            if !self.installed {
                unsafe {
                    libc::unlinkat(self.parent.as_raw_fd(), self.name.as_ptr(), 0);
                }
            }
        }
    }

    let parent_fd = target.parent.as_raw_fd();
    let temp_name = std::ffi::CString::new(format!(".pandacode-write-{}.tmp", crate::storage::id()))
        .map_err(|e| e.to_string())?;
    // `openat` takes its optional mode through varargs. Darwin's `mode_t` is
    // `u16`, so C promotes it to `int`; Linux's `mode_t` is `u32` and remains
    // unsigned when passed through varargs.
    #[cfg(target_vendor = "apple")]
    let create_mode = 0o666 as libc::c_int;
    #[cfg(not(target_vendor = "apple"))]
    let create_mode = 0o666 as libc::mode_t;
    let fd = unsafe {
        libc::openat(
            parent_fd,
            temp_name.as_ptr(),
            libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            create_mode,
        )
    };
    if fd < 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let mut temp = TempEntry { parent: &target.parent, name: temp_name, installed: false };
    let mut file = unsafe { File::from_raw_fd(fd) };
    if let Some(mode) = target.existing_mode {
        if mode & 0o222 == 0 {
            return Err("Scoped write target is not writable".into());
        }
        if unsafe { libc::fchmod(file.as_raw_fd(), mode) } != 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
    }
    file.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    file.sync_all().map_err(|e| e.to_string())?;
    drop(file);

    ensure_scoped_write_target_current(&target)?;
    let result = unsafe {
        libc::renameat(
            parent_fd,
            temp.name.as_ptr(),
            parent_fd,
            target.name.as_ptr(),
        )
    };
    if result != 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    temp.installed = true;
    Ok(())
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
    // SetSecurityInfo requires READ_CONTROL alongside WRITE_DAC to replace the
    // DACL; sharing and the DELETE right needed for temp cleanup stay unchanged.
    let mut file = nt_open_relative(
        HANDLE(parent.as_raw_handle()),
        OsStr::new(&temp_name),
        0x0017_0082, // DELETE | WRITE_DAC | READ_CONTROL | SYNCHRONIZE | FILE_READ_ATTRIBUTES | FILE_WRITE_DATA
        0x3, // share read/write, deliberately no delete sharing while the temp is installed
        2, // FILE_CREATE; collisions fail closed
        0x0020_0060, // OPEN_REPARSE_POINT | SYNCHRONOUS_IO_NONALERT | NON_DIRECTORY_FILE
        0x80, // FILE_ATTRIBUTE_NORMAL
    )
    .map_err(|status| format!("Could not create scoped temporary file: {}", nt_status_message(status)))?;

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
    if let Some(existing) = target.existing.as_ref() {
        preserve_windows_file_dacl(existing, &file)
            .map_err(|error| format!("Could not preserve scoped target permissions: {error}"))?;
    }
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
            .write(FILE_RENAME_INFO_0 { ReplaceIfExists: true });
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
    // FileRenameInformation cannot replace a target that still has an open
    // handle; the target handle is only needed for the DACL copy above, so
    // release it just before the atomic replacement.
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

/// Write bounded UTF-8 text to one validated file path beneath a checkout.
/// This is intended for a caller that has already checked a task-scoped grant;
/// handle-relative path confinement is repeated here so callers cannot bypass it.
pub(crate) fn write_scoped_text_file(root: &Path, path: &str, text: &str) -> Result<(), String> {
    const WRITE_LIMIT: usize = 1024 * 1024;
    if text.len() > WRITE_LIMIT || text.contains('\0') {
        return Err("Scoped file write exceeds the 1 MiB text limit".into());
    }
    #[cfg(unix)]
    {
        let _ = (root, path, text);
        Err("Scoped file writes are disabled on Unix because renameat cannot atomically confirm that target ancestors remain beneath the project root".into())
    }
    #[cfg(windows)]
    {
        let target = resolve_scoped_write_target(root, path)?;
        write_scoped_text_at(target, text)
    }
    #[cfg(not(any(unix, windows)))]
    {
        validate_scoped_write_path(root, path)?;
        Err("Scoped file writes are unavailable on this platform because handle-relative no-follow replacement is unsupported".into())
    }
}

#[derive(Default)]
pub(crate) struct Capture {
    pub(crate) bytes: Vec<u8>,
    pub(crate) truncated: bool,
}
/// Why a bounded run ended without its own exit status, with what the process printed
/// before it was stopped (empty when it never started or its streams did not close).
pub(crate) struct Stopped {
    pub(crate) message: String,
    pub(crate) stdout: Capture,
    pub(crate) stderr: Capture,
}
impl From<String> for Stopped {
    fn from(message: String) -> Self {
        Stopped { message, stdout: Capture::default(), stderr: Capture::default() }
    }
}
impl From<Stopped> for String {
    fn from(stopped: Stopped) -> Self {
        stopped.message
    }
}
pub(crate) struct GitOutput {
    pub(crate) status: ExitStatus,
    pub(crate) stdout: Capture,
    pub(crate) stderr: Capture,
}

fn capture(
    mut pipe: impl Read + Send + 'static,
    limit: usize,
) -> mpsc::Receiver<Result<Capture, String>> {
    let (sender, receiver) = mpsc::sync_channel(1);
    thread::spawn(move || {
        let result = (|| {
            let mut bytes = Vec::with_capacity(limit.min(8192));
            let mut buffer = [0; 8192];
            let mut truncated = false;
            loop {
                let size = pipe.read(&mut buffer).map_err(|e| e.to_string())?;
                if size == 0 {
                    break;
                }
                let keep = size.min(limit.saturating_sub(bytes.len()));
                bytes.extend_from_slice(&buffer[..keep]);
                truncated |= keep < size;
            }
            Ok(Capture { bytes, truncated })
        })();
        let _ = sender.send(result);
    });
    receiver
}

/// Drain both pipes while retaining fixed byte budgets. Git inspection never invokes
/// external diff, fsmonitor, or repository hooks; explicit commits retain normal hooks.
fn run_git(root: &Path, args: &[&str], limit: usize, commit: bool) -> Result<GitOutput, String> {
    run_git_bounded(
        root,
        args,
        limit,
        commit,
        Duration::from_secs(if commit { 120 } else { 30 }),
    )
}
pub(crate) fn run_git_bounded(root: &Path, args: &[&str], limit: usize, commit: bool, timeout: Duration) -> Result<GitOutput, String> {
    run_git_scoped(root, args, limit, commit, timeout, false)
}

fn run_git_scoped(
    root: &Path,
    args: &[&str],
    limit: usize,
    commit: bool,
    timeout: Duration,
    untrusted: bool,
) -> Result<GitOutput, String> {
    run_git_scoped_with_network(root, args, limit, commit, timeout, untrusted, false)
}

fn run_git_scoped_with_network(
    root: &Path,
    args: &[&str],
    limit: usize,
    commit: bool,
    timeout: Duration,
    untrusted: bool,
    network: bool,
) -> Result<GitOutput, String> {
    let mut command = Command::new("git");
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("GIT_") {
            command.env_remove(key);
        }
    }
    command.args([
        "--no-pager",
        "--literal-pathspecs",
        "-c",
        "core.fsmonitor=false",
        "-c",
        "color.ui=false",
    ]);
    if !commit {
        command.args(["-c", "core.hooksPath=/dev/null"]);
    }
    if untrusted {
        for rule in SKIP_HOOKS_PROTOCOLS { command.args(["-c", rule]); }
        if !network { command.args(UNTRUSTED_ARGS); }
        command.args(MAINTENANCE_OFF).envs(UNTRUSTED_ENV);
    }
    command
        .arg("-C")
        .arg(git_path(root))
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_PAGER", "cat")
        .env("GIT_EDITOR", "true")
        .env("LC_ALL", "C");
    run_process(command, "Git", limit, timeout)
}


// Source-derived read gate: remote reads do not inherit checkout filters, submodules, or lazy fetch.
const SKIP_HOOKS_PROTOCOLS: [&str; 7] = [
    "protocol.allow=never",
    "protocol.https.allow=always",
    "protocol.http.allow=always",
    "protocol.ssh.allow=always",
    "protocol.git.allow=always",
    "protocol.file.allow=never",
    "protocol.ext.allow=never",
];

const SKIP_SUBMODULES: [&str; 5] = [
    "diff.ignoreSubmodules=all",
    "status.submoduleSummary=false",
    "submodule.recurse=false",
    "push.recurseSubmodules=no",
    "fetch.recurseSubmodules=false",
];

const INCLUDES_REFUSED: &str = "This repository's git config includes other config files; turn on Full access for remote tasks on this computer to see its changes from the phone.";

const WORKTREE_REFUSED: &str = "This repository's git config points its working tree outside the project (core.worktree); turn on Full access for remote tasks on this computer to see its changes from the phone.";

pub(crate) const UNTRUSTED_ENV: [(&str, &str); 2] = [("GIT_NO_LAZY_FETCH", "1"), ("GIT_TERMINAL_PROMPT", "0")];

pub(crate) const UNTRUSTED_ARGS: [&str; 4] = ["-c", "credential.helper=", "-c", "core.askPass="];

pub(crate) const MAINTENANCE_OFF: [&str; 4] = ["-c", "maintenance.auto=false", "-c", "gc.auto=0"];


fn skip_submodule_args() -> Vec<&'static str> {
    SKIP_SUBMODULES.iter().flat_map(|rule| ["-c", rule]).collect()
}


/// Trust boundary for Git commands delegated to GitHub CLI.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Trust {
    Desktop,
    Phone { full_access: bool },
}
impl Trust {
    pub fn phone(full_access: bool) -> Self { Self::Phone { full_access } }
    pub fn untrusted(self) -> bool { matches!(self, Self::Phone { full_access: false }) }
}

const PLAIN_SCHEMES: [&str; 6] = ["https", "http", "ssh", "git", "git+ssh", "ssh+git"];

/// Whether a remote URL reaches another machine through Git's own transports: a plain-scheme
/// URL or scp-like `host:path`. Never a local path or `file://` (the target repository's
/// receive hooks would run), `<helper>::<address>`, `ext::`, an unknown scheme (a
/// `git-remote-<scheme>` helper) or a value that starts like an option.
fn plain_remote_url(value: &str) -> bool {
    let value = value.trim();
    if value.is_empty() || value.starts_with('-') {
        return false;
    }
    match value.split_once("://") {
        Some((scheme, _)) => PLAIN_SCHEMES.contains(&scheme.to_ascii_lowercase().as_str()),
        None => scp_like_url(value),
    }
}

/// `host:path` as Git reads it: a colon before any slash, with a host longer than one letter
/// (`C:` is a Windows drive). Anything else is a local path.
fn scp_like_url(value: &str) -> bool {
    if value.contains("::") {
        return false;
    }
    let Some((host, _)) = value.split_once(':') else { return false };
    host.len() > 1 && !host.contains(['/', '\\'])
}

/// Whether `branch.*.remote`/`pushRemote` names a remote (resolved through `remote.*.url`,
/// which the allowlist checks itself) or holds a plain network URL. `.` (this repository) and
/// anything path-like refuse: Git would push into a local repository.
fn plain_remote_name(value: &str) -> bool {
    let value = value.trim();
    if value.contains(':') {
        return plain_remote_url(value);
    }
    !value.is_empty() && !value.starts_with(['-', '.']) && !value.contains(['/', '\\'])
}

/// Whether a repository-local config entry is one PandaCode knows runs no program, so a phone
/// may use Git on the checkout with hooks skipped. An allowlist: anything else (filters, diff
/// and merge drivers, signing programs, `url.*.insteadOf`, `protocol.*`, `core.sshCommand`,
/// `core.alternateRefsCommand`, includes, credential helpers, keys Git adds later…) refuses.
/// `core.hooksPath` and `core.fsmonitor` are allowed because every hooks-skipped call
/// overrides both on the command line (see `tool_git_env`).
fn config_entry_is_inert(key: &str, value: &str) -> bool {
    let key = key.to_ascii_lowercase();
    let Some((section, rest)) = key.split_once('.') else { return false };
    let (sub, name) = match rest.rsplit_once('.') {
        Some((sub, name)) => (Some(sub), name),
        None => (None, rest),
    };
    let flag = || matches!(value.trim().to_ascii_lowercase().as_str(), "" | "true" | "false" | "yes" | "no" | "on" | "off" | "1" | "0");
    match (section, sub.is_some(), name) {
        (
            "core",
            false,
            "repositoryformatversion" | "filemode" | "bare" | "logallrefupdates" | "ignorecase" | "precomposeunicode" | "symlinks"
            | "autocrlf" | "eol" | "safecrlf" | "sparsecheckout" | "sparsecheckoutcone" | "hookspath" | "untrackedcache"
            | "checkstat" | "trustctime" | "quotepath",
        ) => true,
        ("core", false, "fsmonitor") => flag(),
        ("remote", true, "url" | "pushurl") | ("submodule", true, "url") => plain_remote_url(value),
        ("branch", true, "remote" | "pushremote") => plain_remote_name(value),
        (
            "remote",
            true,
            "fetch" | "push" | "tagopt" | "prune" | "prunetags" | "mirror" | "promisor" | "partialclonefilter" | "skipdefaultupdate" | "skipfetchall",
        ) => true,
        ("branch", true, "merge" | "rebase" | "description") => true,
        ("submodule", _, "active") => true,
        ("user", false, "name" | "email") => true,
        ("pull", false, "rebase" | "ff") => true,
        ("push", false, "default" | "autosetupremote") => true,
        ("init", false, "defaultbranch") => true,
        ("extensions", false, "worktreeconfig" | "objectformat" | "refstorage" | "partialclone") => true,
        ("fetch", false, "prune" | "prunetags") => true,
        // Thresholds and expiry times only: `gc.recentObjectsHook` is a shell command, and any
        // other gc key Git adds later refuses until it is vetted here.
        (
            "gc",
            false,
            "auto" | "autopacklimit" | "autodetach" | "reflogexpire" | "reflogexpireunreachable" | "pruneexpire" | "worktreepruneexpire"
            | "packrefs" | "aggressivewindow" | "aggressivedepth" | "bigpackthreshold" | "logexpiry",
        ) => true,
        ("gc", true, "reflogexpire" | "reflogexpireunreachable") => true,
        // Signing uses the user's own (global) gpg settings; a local gpg.* key refuses.
        ("commit", false, "gpgsign") => flag(),
        // Written by `git lfs install`; the LFS filter itself lives in the user's global config.
        ("lfs", false, "repositoryformatversion") | ("lfs", true, "access") => true,
        _ => false,
    }
}

/// The keys PandaCode cannot vouch for among `git config --null --list` output (`key\nvalue\0`).
fn program_config_keys(listing: &[u8]) -> Vec<String> {
    let mut keys: Vec<String> = String::from_utf8_lossy(listing)
        .split('\0')
        .filter_map(|entry| {
            let (key, value) = entry.split_once('\n').unwrap_or((entry, ""));
            (!key.is_empty() && !config_entry_is_inert(key, value)).then(|| key.to_string())
        })
        .collect();
    keys.sort();
    keys.dedup();
    keys
}

pub(crate) const TOOL_GIT_CONFIG: [(&str, &str); 6] = [
    ("core.hooksPath", "/dev/null"),
    ("core.fsmonitor", "false"),
    ("protocol.ext.allow", "never"),
    ("protocol.file.allow", "never"),
    ("maintenance.auto", "false"),
    ("gc.auto", "0"),
];

/// Environment for a tool that runs Git itself on a phone's behalf: nothing for the desktop or
/// a Full-access phone; for an untrusted phone [`UNTRUSTED_ENV`] plus [`TOOL_GIT_CONFIG`] as
/// environment config (which outranks every config file, like `-c`).
pub(crate) fn tool_git_env(trust: Trust) -> Vec<(String, String)> {
    if !trust.untrusted() {
        return Vec::new();
    }
    let mut env: Vec<(String, String)> = UNTRUSTED_ENV.iter().map(|(key, value)| (key.to_string(), value.to_string())).collect();
    env.push(("GIT_CONFIG_COUNT".into(), TOOL_GIT_CONFIG.len().to_string()));
    for (index, (key, value)) in TOOL_GIT_CONFIG.iter().enumerate() {
        env.push((format!("GIT_CONFIG_KEY_{index}"), key.to_string()));
        env.push((format!("GIT_CONFIG_VALUE_{index}"), value.to_string()));
    }
    env
}

/// Check repository-local programs before an untrusted phone's GitHub merge.
pub(crate) fn refuse_untrusted_programs(root: &Path, trust: Trust) -> Result<(), String> {
    refuse_untrusted_programs_for(root, trust, "merge")
}

pub(crate) fn refuse_untrusted_programs_for(root: &Path, trust: Trust, action: &str) -> Result<(), String> {
    if !trust.untrusted() { return Ok(()); }
    let mut keys: Vec<String> = local_config_listings(root)?.iter().flat_map(|listing| program_config_keys(listing)).collect();
    keys.sort();
    keys.dedup();
    if !keys.is_empty() {
        return Err(format!("This repository's git config runs programs ({}); turn on Full access for remote tasks on this computer to {action} from the phone.", keys.join(", ")));
    }
    refuse_submodules_for(root, action)
}

/// A remote start's Git command. An untrusted checkout cannot supply executable configuration,
/// hooks or submodules. Only network fetches retain the user's own credential helper.
pub(crate) fn git_change(root: &Path, args: &[&str], limit: usize, timeout: Duration, network: bool, trust: Trust) -> Result<GitOutput, String> {
    if !trust.untrusted() {
        let mut command = Command::new("git");
        command.arg("-C").arg(git_path(root)).args(args);
        return run_process(command, "Git", limit, timeout);
    }
    refuse_untrusted_programs_for(root, trust, "start a task")?;
    let mut all = skip_submodule_args();
    all.extend_from_slice(args);
    run_git_scoped_with_network(root, &all, limit, false, timeout, true, network)
}

fn git_worktree_for(root: &Path, args: &[&str], limit: usize, trust: Trust) -> Result<GitOutput, String> {
    if !trust.untrusted() { return run_git(root, args, limit, false); }
    let mut all = skip_submodule_args();
    all.extend_from_slice(args);
    run_git_scoped(root, &all, limit, false, Duration::from_secs(30), true)
}

fn refuse_submodules_for(root: &Path, action: &str) -> Result<(), String> {
    let mut found = root.join(".gitmodules").exists() || root.join(".git").join("modules").exists();
    if !found {
        let output = checked(run_git(root, &["rev-parse", "--git-common-dir"], 8192, false)?)?;
        let common = String::from_utf8_lossy(&output.bytes).trim_end_matches(['\n', '\r']).to_string();
        found = !common.is_empty() && root.join(common).join("modules").exists();
    }
    if found {
        return Err(format!("This repository has submodules, which carry their own git config; turn on Full access for remote tasks on this computer to {action} from the phone."));
    }
    Ok(())
}

fn local_config_listings(root: &Path) -> Result<Vec<Vec<u8>>, String> {
    const LIMIT: usize = 256 * 1024;
    let mut listings = Vec::new();
    for scope in ["--local", "--worktree"] {
        let output = run_git(root, &["config", scope, "--null", "--list"], LIMIT, false)?;
        // --worktree fails without extensions.worktreeConfig in a linked worktree: nothing to read.
        // --local exits 1 with no entries only when the file is empty or missing.
        if !output.status.success() {
            if scope == "--local" && !output.stdout.bytes.is_empty() {
                return Err("Could not read this repository's git config.".into());
            }
            continue;
        }
        if output.stdout.truncated {
            return Err("This repository's git config is too large to check; turn on Full access for remote tasks on this computer to use Git from the phone.".into());
        }
        listings.push(output.stdout.bytes);
    }
    Ok(listings)
}


fn untrusted_inspection_args(root: &Path) -> Result<Vec<String>, String> {
    let listings = local_config_listings(root)?;
    let entries: Vec<String> = listings.iter().flat_map(|listing| String::from_utf8_lossy(listing).split('\0').map(str::to_owned).collect::<Vec<_>>()).collect();
    if entries.iter().any(|entry| config_entry_includes(entry)) {
        return Err(INCLUDES_REFUSED.into());
    }
    if entries.iter().any(|entry| config_entry_moves_worktree(entry)) {
        return Err(WORKTREE_REFUSED.into());
    }
    let mut risky: Vec<String> = entries.iter().filter_map(|entry| network_program_key(entry)).collect();
    if !risky.is_empty() {
        risky.sort();
        risky.dedup();
        return Err(format!(
            "This repository's git config can run programs or fetch from the network while reading it ({}); turn on Full access for remote tasks on this computer to see its changes from the phone.",
            risky.join(", ")
        ));
    }
    let mut names: Vec<String> = entries.iter().filter_map(|entry| filter_name(entry)).collect();
    names.sort();
    names.dedup();
    let mut args: Vec<String> = Vec::new();
    for name in &names {
        if name.contains('=') || name.contains('\n') {
            return Err("This repository's git config defines a filter PandaCode cannot switch off; turn on Full access for remote tasks on this computer to see its changes from the phone.".into());
        }
        for (option, value) in [("clean", ""), ("smudge", ""), ("process", ""), ("required", "false")] {
            args.extend(["-c".to_string(), format!("filter.{name}.{option}={value}")]);
        }
    }
    args.extend(skip_submodule_args().into_iter().map(String::from));
    Ok(args)
}


fn network_program_key(entry: &str) -> Option<String> {
    let (key, value) = entry.split_once('\n').unwrap_or((entry, ""));
    let lower = key.to_ascii_lowercase();
    let value = value.trim().to_ascii_lowercase();
    let falsy = matches!(value.as_str(), "false" | "no" | "off" | "0");
    let risky = match lower.as_str() {
        "core.sshcommand" | "core.askpass" => true,
        "extensions.partialclone" => !value.is_empty(),
        _ if lower.starts_with("credential.") => true,
        _ if lower.starts_with("remote.") && lower.ends_with(".promisor") => !falsy,
        _ => false,
    };
    risky.then_some(lower)
}


fn config_entry_moves_worktree(entry: &str) -> bool {
    entry.split_once('\n').map_or(entry, |(key, _)| key).eq_ignore_ascii_case("core.worktree")
}


fn config_entry_includes(entry: &str) -> bool {
    let key = entry.split_once('\n').map_or(entry, |(key, _)| key).to_ascii_lowercase();
    key.starts_with("include.") || key.starts_with("includeif.")
}


fn inspection_args<'a>(untrusted: Option<&'a [String]>, subcommand: &[&'a str]) -> Vec<&'a str> {
    let mut args: Vec<&str> = untrusted.map(|prefix| prefix.iter().map(String::as_str).collect()).unwrap_or_default();
    args.extend_from_slice(&subcommand[..1]);
    if untrusted.is_some() {
        args.push("--ignore-submodules=all");
    }
    args.extend_from_slice(&subcommand[1..]);
    args
}


fn filter_name(entry: &str) -> Option<String> {
    let key = entry.split_once('\n').map_or(entry, |(key, _)| key);
    key.get(..7).filter(|head| head.eq_ignore_ascii_case("filter."))?;
    let (name, _) = key[7..].rsplit_once('.')?;
    (!name.is_empty()).then(|| name.to_string())
}


fn run_git_inspecting(root: &Path, args: &[&str], limit: usize, untrusted: bool) -> Result<GitOutput, String> {
    run_git_scoped(root, args, limit, false, Duration::from_secs(30), untrusted)
}

pub(crate) fn git_inspect_for_phone(root: &Path, args: &[&str], limit: usize, timeout: Duration, full_access: bool) -> Result<GitOutput, String> {
    let prefix = if full_access { Vec::new() } else { untrusted_inspection_args(root)? };
    let mut all: Vec<&str> = prefix.iter().map(String::as_str).collect();
    all.extend_from_slice(args);
    run_git_scoped(root, &all, limit, false, timeout, !full_access)
}

/// Run a prepared external command with a null stdin, byte-bounded pipes, and a
/// deadline that also stops the process group, so no tool can hold the app.
pub(crate) fn run_process(
    command: Command,
    tool: &str,
    limit: usize,
    timeout: Duration,
) -> Result<GitOutput, String> {
    run_bounded(command, tool, limit, 16 * 1024, ProcessDeadline::Relative(timeout), None, None)
}

/// `run_process_graceful_until` that is only stopped by its timeout (tests).
#[cfg(all(test, unix))]
pub(crate) fn run_process_graceful(
    command: Command,
    tool: &str,
    limit: usize,
    timeout: Duration,
    grace: Duration,
) -> Result<GitOutput, String> {
    run_process_graceful_until(command, tool, limit, timeout, Graceful { grace, stop: &|| false })
}

/// How a graceful run ends early: `stop` is asked every `STOP_POLL` while it
/// runs, and once it says so the run is stopped as at its timeout.
pub(crate) struct Graceful<'a> {
    pub grace: Duration,
    pub stop: &'a dyn Fn() -> bool,
}

const STOP_POLL: Duration = Duration::from_secs(2);

/// Like `run_process`, but at `timeout` (or once `graceful.stop` says so) the
/// process group is first asked to stop (SIGTERM; on Windows a plain
/// `taskkill /T`) and given `graceful.grace` to exit before it is killed, so a
/// tool can save what it was writing (see `ask_to_stop`); a clean exit when
/// asked still gives its own output.
pub(crate) fn run_process_graceful_until(command: Command, tool: &str, limit: usize, timeout: Duration, graceful: Graceful) -> Result<GitOutput, String> {
    run_bounded(command, tool, limit, 16 * 1024, ProcessDeadline::Relative(timeout), None, Some(graceful))
}

/// Like `run_process`, but feeds `input` to stdin (from a thread, then closes it) and keeps
/// up to `limit` bytes of stderr too, for tools that report their errors there.
pub(crate) fn run_process_with_input(
    command: Command,
    tool: &str,
    limit: usize,
    timeout: Duration,
    input: Option<&[u8]>,
) -> Result<GitOutput, String> {
    run_bounded(command, tool, limit, limit, ProcessDeadline::Relative(timeout), input, None)
}

/// Run with an absolute deadline and a cooperative guard checked before spawning
/// and while the child runs. A guard failure stops and reaps the process group;
/// the error keeps what the process printed before it was stopped.
pub(crate) fn run_process_with_input_until(
    command: Command,
    tool: &str,
    limit: usize,
    deadline: Instant,
    input: Option<&[u8]>,
    running: &dyn Fn() -> Result<(), String>,
) -> Result<GitOutput, Stopped> {
    run_bounded_keeping(command, tool, limit, limit, ProcessDeadline::Guarded { deadline, running, desktop_lease: false }, input, None)
}

/// Spawn a scoped native effect under the desktop lease. The existing guard
/// checks its authority before spawn and while the child is running.
pub(crate) fn run_process_guarded(
    command: Command,
    tool: &str,
    limit: usize,
    timeout: Duration,
    still_authorized: impl Fn() -> bool,
) -> Result<GitOutput, String> {
    let running = || {
        if still_authorized() { Ok(()) } else { Err(format!("{tool} authorization revoked.")) }
    };
    run_bounded(command, tool, limit, 16 * 1024, ProcessDeadline::Guarded {
        deadline: Instant::now() + timeout, running: &running, desktop_lease: true,
    }, None, None)
}

#[derive(Clone, Copy)]
enum ProcessDeadline<'a> {
    Relative(Duration),
    Guarded { deadline: Instant, running: &'a dyn Fn() -> Result<(), String>, desktop_lease: bool },
}

fn run_bounded(
    command: Command,
    tool: &str,
    limit: usize,
    stderr_limit: usize,
    budget: ProcessDeadline,
    input: Option<&[u8]>,
    graceful: Option<Graceful>,
) -> Result<GitOutput, String> {
    run_bounded_keeping(command, tool, limit, stderr_limit, budget, input, graceful).map_err(String::from)
}

/// How long a stopped process's streams get to deliver what it printed.
const STOPPED_DRAIN: Duration = Duration::from_secs(1);

fn run_bounded_keeping(
    mut command: Command,
    tool: &str,
    limit: usize,
    stderr_limit: usize,
    budget: ProcessDeadline,
    input: Option<&[u8]>,
    graceful: Option<Graceful>,
) -> Result<GitOutput, Stopped> {
    crate::child_env::sanitize(&mut command);
    #[cfg(unix)]
    command.process_group(0);
    #[cfg(windows)]
    command.creation_flags(0x08000000);
    command
        .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let timed_out = || format!("{tool} operation timed out. Check the repository before retrying.");
    let launch_lease = if matches!(budget, ProcessDeadline::Guarded { desktop_lease: true, .. }) {
        Some(crate::providers::acquire_desktop_provider_launch_lease()?)
    } else { None };
    let running = match budget {
        ProcessDeadline::Relative(_) => None,
        ProcessDeadline::Guarded { deadline, running, .. } => {
            running()?;
            if Instant::now() >= deadline {
                return Err(timed_out().into());
            }
            Some(running)
        }
    };
    let mut child = command
        .spawn()
        .map_err(|e| format!("Could not start {tool}: {e}"))?;
    drop(launch_lease);
    let process_id = child.id();
    // The job ends the whole tree when it closes; without one, cleanup relies on
    // `taskkill /T /F` alone, so say so where a surviving tree can be traced.
    #[cfg(windows)]
    let job = crate::providers::windows_job::Job::attach(process_id);
    #[cfg(windows)]
    if job.is_none() {
        eprintln!("{tool}: could not place process {process_id} in a Windows job object; cleanup falls back to taskkill");
    }
    #[cfg(windows)]
    let in_job = job.is_some();
    #[cfg(not(windows))]
    let in_job = true;
    if let (Some(mut stdin), Some(input)) = (child.stdin.take(), input) {
        let input = input.to_vec();
        // A process that exits without reading gives a broken pipe; its status tells the story.
        thread::spawn(move || {
            let _ = stdin.write_all(&input);
        });
    }
    let stdout = capture(
        child
            .stdout
            .take()
            .ok_or(format!("Missing {tool} stdout"))?,
        limit,
    );
    let stderr = capture(
        child
            .stderr
            .take()
            .ok_or(format!("Missing {tool} stderr"))?,
        stderr_limit,
    );
    let mut deadline = match budget {
        ProcessDeadline::Relative(timeout) => Instant::now() + timeout,
        ProcessDeadline::Guarded { deadline, .. } => deadline,
    };
    // Most git calls finish in a few ms; back off from 1 ms so they aren't rounded up to 10.
    let mut pause = Duration::from_millis(1);
    let mut next_poll = Instant::now() + STOP_POLL;
    let status = loop {
        let canceled = running.and_then(|running| running().err());
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if canceled.is_none() && Instant::now() < deadline && !asked_to_stop(graceful.as_ref(), &mut next_poll) => {
                thread::sleep(pause.min(deadline.saturating_duration_since(Instant::now())));
                pause = (pause * 2).min(Duration::from_millis(10));
            }
            Ok(None) => {
                let left = graceful.as_ref().is_some_and(|graceful| ask_to_stop(process_id, graceful.grace, || child_exited(&mut child, process_id)));
                // The leader is not reaped yet: its group id is still ours.
                stop_process_group(process_id, in_job);
                // It exited cleanly when asked to stop: its own status and
                // output (the streams get a moment to close), not a timeout.
                if left {
                    if let Ok(status) = child.wait().map_err(drop).and_then(|status| status.success().then_some(status).ok_or(())) {
                        deadline = Instant::now() + Duration::from_secs(1);
                        break status;
                    }
                }
                let _ = child.kill();
                let _ = child.wait();
                // The group is gone, so its pipes close: keep what it printed before.
                let until = Instant::now() + STOPPED_DRAIN;
                let partial = |stream: &mpsc::Receiver<Result<Capture, String>>| {
                    stream.recv_timeout(until.saturating_duration_since(Instant::now())).ok().and_then(Result::ok).unwrap_or_default()
                };
                return Err(Stopped { message: canceled.unwrap_or_else(timed_out), stdout: partial(&stdout), stderr: partial(&stderr) });
            }
            Err(e) => {
                stop_process_group(process_id, in_job);
                let _ = child.kill();
                let _ = child.wait();
                return Err(e.to_string().into());
            }
        }
    };
    let finish = |stream: &mpsc::Receiver<Result<Capture, String>>, name: &str| {
        let drain_deadline = deadline.min(Instant::now() + Duration::from_secs(1));
        let result = loop {
            if let Some(error) = running.and_then(|running| running().err()) {
                break Err(error);
            }
            let remaining = drain_deadline.saturating_duration_since(Instant::now());
            if running.is_some() && Instant::now() >= deadline {
                break Err(timed_out());
            }
            let wait = if running.is_some() { remaining.min(Duration::from_millis(10)) } else { remaining };
            match stream.recv_timeout(wait) {
                Ok(result) => return result,
                Err(mpsc::RecvTimeoutError::Timeout) if Instant::now() < drain_deadline => continue,
                Err(_) => break Err(format!("{tool} {name} stream did not close")),
            }
        };
        stop_process_group(process_id, in_job);
        result
    };
    let drained_out = finish(&stdout, "output");
    let drained_err = match &drained_out {
        Ok(_) => finish(&stderr, "error"),
        Err(error) => Err(error.clone()),
    };
    match (drained_out, drained_err) {
        (Ok(stdout), Ok(stderr)) => Ok(GitOutput {
            status,
            stdout,
            stderr,
        }),
        // Stopped or out of time while reading what a finished process printed: the group
        // is stopped, so its pipes close; keep that output with the reason.
        (out, err) => {
            let message = out.as_ref().err().or(err.as_ref().err()).cloned().unwrap_or_default();
            let until = Instant::now() + STOPPED_DRAIN;
            let keep = |drained: Result<Capture, String>, stream: &mpsc::Receiver<Result<Capture, String>>| {
                drained.or_else(|_| stream.recv_timeout(until.saturating_duration_since(Instant::now())).map_err(drop).and_then(|r| r.map_err(drop))).unwrap_or_default()
            };
            Err(Stopped { message, stdout: keep(out, &stdout), stderr: keep(err, &stderr) })
        }
    }
}

/// Read-only index enumeration: no refresh, checkout, filters, refs, or index writes.
#[cfg(test)]
pub(crate) type TurnSnapshotPaths = (Vec<String>, Vec<String>, bool);
#[cfg(test)]
pub(crate) fn turn_snapshot_paths(
    root: &Path,
    deadline: Instant,
) -> Result<Option<TurnSnapshotPaths>, String> {
    let remaining = || {
        deadline
            .checked_duration_since(Instant::now())
            .ok_or_else(|| "Change tracking exceeded its time budget.".to_owned())
    };
    let output = run_git_bounded(
        root,
        &[
            "ls-files",
            "--cached",
            "--others",
            "--exclude-standard",
            "-z",
        ],
        1024 * 1024,
        false,
        remaining()?,
    )?;
    if !output.status.success() {
        if String::from_utf8_lossy(&output.stderr.bytes).contains("not a git repository") {
            return Ok(None);
        }
        return checked(output).map(|_| None);
    }
    let mut truncated = output.stdout.truncated;
    let mut parse = |bytes: &[u8]| {
        let end = bytes.iter().rposition(|b| *b == 0).map_or(0, |i| i + 1);
        if end < bytes.len() {
            truncated = true;
        }
        bytes[..end]
            .split(|c| *c == 0)
            .filter(|s| !s.is_empty())
            .filter_map(|s| match std::str::from_utf8(s) {
                Ok(path) => Some(path.to_owned()),
                Err(_) => {
                    truncated = true;
                    None
                }
            })
            .collect::<Vec<_>>()
    };
    let paths = parse(&output.stdout.bytes);
    let ignored = run_git_bounded(
        root,
        &[
            "ls-files",
            "--others",
            "--ignored",
            "--exclude-standard",
            "--directory",
            "-z",
        ],
        1024 * 1024,
        false,
        remaining()?,
    )?;
    let ignored = checked(ignored)?;
    let excluded = parse(&ignored.bytes);
    truncated |= ignored.truncated;
    Ok(Some((paths, excluded, truncated)))
}

/// Asks a timed-out process group to stop (SIGTERM) and waits up to `grace`
/// for its leader to exit, without reaping it: the group id stays held until
/// `stop_process_group` has killed whatever is left, so it can't be reused.
/// Whether the leader exited within the grace.
/// Windows spends at most `WINDOWS_GRACE` asking with `taskkill /T` and waiting:
/// that request reaches only processes with a window, so tools run with
/// CREATE_NO_WINDOW (and their children) may ignore it and need the forced
/// stop (`taskkill /T /F`) that follows.
fn ask_to_stop(process_id: u32, grace: Duration, mut exited: impl FnMut() -> bool) -> bool {
    #[cfg(unix)]
    unsafe {
        libc::kill(-(process_id as i32), libc::SIGTERM);
    }
    #[cfg(not(any(unix, windows)))]
    let _ = process_id;
    #[cfg(windows)]
    let grace = grace.min(WINDOWS_GRACE);
    let until = Instant::now() + grace;
    #[cfg(windows)]
    let _ = windows_taskkill(
        process_id,
        false,
        until.min(Instant::now() + TASKKILL_TIMEOUT),
    );
    while Instant::now() < until {
        if exited() {
            return true;
        }
        thread::sleep(
            Duration::from_millis(20).min(until.saturating_duration_since(Instant::now())),
        );
    }
    false
}

/// The most a Windows process gets for graceful shutdown, including `taskkill /T`.
#[cfg(windows)]
const WINDOWS_GRACE: Duration = Duration::from_secs(5);

#[cfg(windows)]
const TASKKILL_TIMEOUT: Duration = Duration::from_secs(1);

/// Whether `taskkill` finished before `deadline`.
#[cfg(windows)]
fn windows_taskkill(process_id: u32, force: bool, deadline: Instant) -> bool {
    if Instant::now() >= deadline {
        return false;
    }
    let mut command = Command::new("taskkill.exe");
    command
        .creation_flags(0x08000000)
        .args(["/PID", &process_id.to_string(), "/T"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if force {
        command.arg("/F");
    }
    match command.spawn() {
        Ok(mut child) => wait_for_windows_cleanup(&mut child, deadline),
        Err(_) => false,
    }
}

/// Whether `child` exited before `deadline`.
#[cfg(windows)]
fn wait_for_windows_cleanup(child: &mut std::process::Child, deadline: Instant) -> bool {
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return true,
            Ok(None) if Instant::now() < deadline => {
                thread::sleep(
                    Duration::from_millis(10)
                        .min(deadline.saturating_duration_since(Instant::now())),
                );
            }
            _ => break,
        }
    }
    // Closing the process handle is sufficient on Windows. A wait here
    // could delay the caller's direct kill and reap of the original child.
    let _ = child.kill();
    false
}

/// Whether `graceful.stop` says to stop now, asked at most every `STOP_POLL`.
fn asked_to_stop(graceful: Option<&Graceful>, next_poll: &mut Instant) -> bool {
    let Some(graceful) = graceful.filter(|_| Instant::now() >= *next_poll) else { return false };
    *next_poll = Instant::now() + STOP_POLL;
    (graceful.stop)()
}

/// Whether the child has exited. Unix: unreaped, so its group id stays held
/// for `stop_process_group`; elsewhere `Child` keeps its handle open, so the
/// id can't be reused either.
fn child_exited(child: &mut std::process::Child, process_id: u32) -> bool {
    #[cfg(unix)]
    {
        let _ = child;
        exited_unreaped(process_id)
    }
    #[cfg(not(unix))]
    {
        let _ = process_id;
        matches!(child.try_wait(), Ok(Some(_)))
    }
}

/// Whether the child `process_id` has exited, leaving it unreaped (WNOWAIT).
#[cfg(unix)]
fn exited_unreaped(process_id: u32) -> bool {
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    let flags = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
    let status = unsafe { libc::waitid(libc::P_PID, process_id as libc::id_t, &mut info, flags) };
    status == 0 && unsafe { info.si_pid() } != 0
}

/// `in_job`: Windows only, whether a job object also holds the tree (it ends the
/// tree when `run_process` returns), so a slow `taskkill` need not be reported.
fn stop_process_group(process_id: u32, in_job: bool) {
    #[cfg(unix)]
    // Each Git command owns a fresh group, so timeout cleanup includes its hooks.
    unsafe {
        libc::kill(-(process_id as i32), libc::SIGKILL);
    }
    #[cfg(windows)]
    if !windows_taskkill(process_id, true, Instant::now() + TASKKILL_TIMEOUT) && !in_job {
        eprintln!("taskkill /T /F did not finish for process {process_id} within {TASKKILL_TIMEOUT:?} and no job object holds it; its process tree may still be running");
    }
    #[cfg(not(windows))]
    let _ = in_job;
    #[cfg(not(any(unix, windows)))]
    let _ = process_id;
}

pub(crate) fn checked(output: GitOutput) -> Result<Capture, String> {
    if output.status.success() {
        return Ok(output.stdout);
    }
    let message = String::from_utf8_lossy(&output.stderr.bytes)
        .trim()
        .to_string();
    Err(if message.is_empty() {
        "Git operation failed".into()
    } else {
        message
    })
}

fn repository_root(root: &Path) -> Result<bool, String> {
    let output = run_git(root, &["rev-parse", "--show-toplevel"], 8192, false)?;
    if !output.status.success() {
        // Only a genuine non-repository is an empty Git state. Permission errors,
        // broken configuration, and other failures must remain visible to users.
        if String::from_utf8_lossy(&output.stderr.bytes)
            .trim_start()
            .starts_with("fatal: not a git repository")
        {
            return Ok(false);
        }
        return checked(output).map(|_| false);
    }
    let path = std::str::from_utf8(&output.stdout.bytes)
        .map_err(|_| "Repository path is not UTF-8")?
        .trim_end_matches('\n');
    Ok(fs::canonicalize(path).map_err(|e| e.to_string())? == root)
}

const REPOSITORY_TTL: Duration = Duration::from_secs(30);

/// Roots that `rev-parse` recently confirmed, so repeated diffs skip a process.
fn verified_repositories() -> &'static Mutex<HashMap<PathBuf, Instant>> {
    static VERIFIED: OnceLock<Mutex<HashMap<PathBuf, Instant>>> = OnceLock::new();
    VERIFIED.get_or_init(Default::default)
}

fn forget_repository(root: &Path) {
    if let Ok(mut verified) = verified_repositories().lock() {
        verified.remove(root);
    }
}

fn require_repository(root: &Path) -> Result<(), String> {
    if is_repository(root)? {
        Ok(())
    } else {
        Err("Open the Git repository's root folder to use Git actions".into())
    }
}

/// `repository_root`, remembered for `REPOSITORY_TTL` while `.git` still looks intact.
fn is_repository(root: &Path) -> Result<bool, String> {
    let fresh = verified_repositories()
        .lock()
        .is_ok_and(|verified| verified.get(root).is_some_and(|at| at.elapsed() < REPOSITORY_TTL));
    // The `.git` check catches a repository removed or moved since it was verified, which
    // would otherwise let Git fall back to an enclosing repository.
    let git = root.join(".git");
    if fresh && (git.is_file() || git.join("HEAD").is_file()) {
        return Ok(true);
    }
    forget_repository(root);
    let repository = repository_root(root)?;
    if repository {
        if let Ok(mut verified) = verified_repositories().lock() {
            verified.insert(root.to_path_buf(), Instant::now());
        }
    }
    Ok(repository)
}

pub fn git_status(root: &Path) -> Result<GitStatus, String> {
    if !is_repository(root)? {
        return Ok(GitStatus {
            branch: String::new(),
            files: vec![],
            is_repo: false,
        });
    }
    let status = read_status(root);
    if status.is_err() {
        // As in `git_diff`: a failure may mean the repository is gone.
        forget_repository(root);
    }
    status
}

/// `git status` for a root already known to be the repository root.
fn read_status(root: &Path) -> Result<GitStatus, String> {
    status_with(root, None)
}

pub(crate) fn git_status_for_phone(root: &Path, full_access: bool) -> Result<GitStatus, String> {
    if !is_repository(root)? { return Ok(GitStatus { branch: String::new(), files: vec![], is_repo: false }); }
    let result = (|| {
        let prefix = if full_access { None } else { Some(untrusted_inspection_args(root)?) };
        status_with(root, prefix.as_deref())
    })();
    if result.is_err() { forget_repository(root); }
    result
}

fn status_with(root: &Path, untrusted: Option<&[String]>) -> Result<GitStatus, String> {
    let args = inspection_args(untrusted, &["status", "--porcelain=v1", "--branch", "-z", "--untracked-files=all"]);
    let output = checked(run_git_inspecting(root, &args, STATUS_LIMIT, untrusted.is_some())?)?;
    if output.truncated {
        return Err("Git status exceeds the 1 MiB inspection limit".into());
    }
    let mut parts = output
        .bytes
        .split(|byte| *byte == 0)
        .filter(|v| !v.is_empty());
    let mut branch = String::new();
    let mut files = Vec::new();
    while let Some(entry) = parts.next() {
        if entry.starts_with(b"## ") {
            let header =
                std::str::from_utf8(&entry[3..]).map_err(|_| "Branch name is not UTF-8")?;
            branch = header
                .strip_prefix("No commits yet on ")
                .or_else(|| header.strip_prefix("Initial commit on "))
                .unwrap_or(header)
                .split("...")
                .next()
                .unwrap_or(header)
                .to_string();
            continue;
        }
        if entry.len() < 4 || entry[2] != b' ' {
            return Err("Invalid Git status response".into());
        }
        let path = std::str::from_utf8(&entry[3..])
            .map_err(|_| "A changed filename is not UTF-8")?
            .to_string();
        files.push(GitFile {
            path,
            index: char::from(entry[0]).to_string(),
            working: char::from(entry[1]).to_string(),
        });
        if matches!(entry[0], b'R' | b'C') || matches!(entry[1], b'R' | b'C') {
            parts.next().ok_or("Incomplete Git rename record")?;
        }
        if files.len() > FILE_COUNT_LIMIT {
            return Err("More than 5,000 changed files; use Git in the terminal".into());
        }
    }
    Ok(GitStatus {
        branch,
        files,
        is_repo: true,
    })
}

fn diff_text(bytes: &[u8], truncated: bool) -> String {
    let mut text = String::from_utf8_lossy(bytes).into_owned();
    if truncated || text.len() > DIFF_LIMIT {
        let mut end = (DIFF_LIMIT - TRUNCATED.len()).min(text.len());
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        text.push_str(TRUNCATED);
    }
    text
}

/// The path itself when Git reports it untracked (exact match, as in `git status`).
fn untracked_path(root: &Path, path: &str, untrusted: Option<&[String]>) -> Result<Vec<String>, String> {
    let mut args: Vec<&str> = untrusted.map(|prefix| prefix.iter().map(String::as_str).collect()).unwrap_or_default();
    args.extend(["ls-files", "--others", "--exclude-standard", "-z", "--", path]);
    let output = checked(run_git_inspecting(root, &args, STATUS_LIMIT, untrusted.is_some())?)?;
    let untracked = output.bytes.split(|byte| *byte == 0).any(|entry| entry == path.as_bytes());
    Ok(if untracked { vec![path.to_string()] } else { Vec::new() })
}

pub fn git_diff(root: &Path, path: Option<String>, staged: bool) -> Result<String, String> {
    let diff = diff_repository(root, path, staged);
    if diff.is_err() {
        // A failure may mean the repository is gone; verify it again next time.
        forget_repository(root);
    }
    diff
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompareCommit {
    pub hash: String,
    pub short: String,
    pub subject: String,
}
/// What a branch adds to a base: the commits (newest first) and the files they change.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitCompare {
    pub base: String,
    pub files: Vec<GitFile>,
    pub commits: Vec<CompareCommit>,
}

/// Resolve only local branches, then pin the base and HEAD to commits. A selected commit
/// must belong to the comparison range; raw revision expressions never reach Git.
fn compare_revisions(root: &Path, base: &str, commit: Option<&str>) -> Result<(String, String, Vec<String>), String> {
    if base.is_empty() || base.starts_with('-') || base.chars().any(|c| c.is_control() || c.is_whitespace())
        || !git_branches(root)?.branches.iter().any(|name| name == base) {
        return Err("Choose an existing local base branch".into());
    }
    let resolve = |rev: &str| -> Result<String, String> {
        let spec = format!("{rev}^{{commit}}");
        let output = checked(run_git_inspecting(root, &["rev-parse", "--verify", "--end-of-options", &spec], 8192, false)?)?;
        let hash = String::from_utf8_lossy(&output.bytes).trim().to_string();
        if !matches!(hash.len(), 40 | 64) || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("Invalid Git commit identity".into());
        }
        Ok(hash)
    };
    let base_id = resolve(&format!("refs/heads/{base}"))?;
    let head_id = resolve("HEAD")?;
    let range = if let Some(commit) = commit {
        if !matches!(commit.len(), 40 | 64) || !commit.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("Invalid comparison commit".into());
        }
        let id = resolve(commit)?;
        let ancestor = |left: &str, right: &str| -> Result<bool, String> {
            let output = run_git_inspecting(root, &["merge-base", "--is-ancestor", left, right], 8192, false)?;
            match output.status.code() {
                Some(0) => Ok(true),
                Some(1) => Ok(false),
                _ => Err("Could not check comparison ancestry".into()),
            }
        };
        if !ancestor(&id, &head_id)? || ancestor(&id, &base_id)? {
            return Err("That commit is outside this branch comparison".into());
        }
        let parent = resolve(&format!("{id}^1"))?;
        vec![parent, id]
    } else {
        vec![format!("{base_id}...{head_id}")]
    };
    Ok((base_id, head_id, range))
}

/// The commits and changed files of the current branch against `base` (the commits since the
/// merge base), or of the single `commit` among them.
pub fn git_compare(root: &Path, base: &str, commit: Option<&str>) -> Result<GitCompare, String> {
    require_repository(root)?;
    let (base_id, head_id, range) = compare_revisions(root, base, commit)?;
    let mut args: Vec<&str> = DIFF_PREFIX_CONFIG.to_vec();
    args.extend(inspection_args(None, &["diff", "--no-ext-diff", "--no-textconv", "--submodule=short", "--name-status", "--no-renames", "-z"]));
    args.extend(range.iter().map(String::as_str));
    args.push("--");
    let names = checked(run_git_inspecting(root, &args, STATUS_LIMIT, false)?)?;
    if names.truncated {
        return Err("Git status exceeds the 1 MiB inspection limit".into());
    }
    let mut parts = names.bytes.split(|byte| *byte == 0).filter(|v| !v.is_empty());
    let mut files = Vec::new();
    while let (Some(code), Some(path)) = (parts.next(), parts.next()) {
        files.push(GitFile {
            path: String::from_utf8_lossy(path).into_owned(),
            index: String::from_utf8_lossy(&code[..1]).into_owned(),
            working: " ".into(),
        });
        if files.len() > FILE_COUNT_LIMIT {
            return Err(format!("More than {} changed files; use Git in the terminal", FILE_COUNT_LIMIT));
        }
    }
    let log_range = format!("{base_id}..{head_id}");
    let mut args: Vec<&str> = inspection_args(None, &["log", "--no-color", "--max-count=300", "-z", "--format=%H%x1f%h%x1f%s"]);
    args.push(&log_range);
    args.push("--");
    let log = checked(run_git_inspecting(root, &args, STATUS_LIMIT, false)?)?;
    if log.truncated {
        return Err("Git commit history exceeds the 1 MiB inspection limit".into());
    }
    let commits = log
        .bytes
        .split(|byte| *byte == 0)
        .filter(|v| !v.is_empty())
        .filter_map(|record| {
            let text = String::from_utf8_lossy(record);
            let mut fields = text.trim_start_matches('\n').splitn(3, '\u{1f}');
            Some(CompareCommit { hash: fields.next()?.into(), short: fields.next()?.into(), subject: fields.next()?.into() })
        })
        .collect();
    Ok(GitCompare { base: base.to_string(), files, commits })
}

/// The diff of one file in a [`git_compare`].
pub fn git_compare_diff(root: &Path, base: &str, commit: Option<&str>, path: &str) -> Result<String, String> {
    require_repository(root)?;
    scoped_path(root, path)?;
    let (_, _, range) = compare_revisions(root, base, commit)?;
    let mut args: Vec<&str> = DIFF_PREFIX_CONFIG.to_vec();
    args.push("--literal-pathspecs");
    args.extend(inspection_args(None, &[
        "diff", DIFF_PATH_PREFIXES[0], DIFF_PATH_PREFIXES[1], "--no-ext-diff", "--no-textconv", "--no-color", "--submodule=short", "--no-renames", "--unified=3",
    ]));
    args.extend(range.iter().map(String::as_str));
    args.extend(["--", path]);
    let output = checked(run_git_inspecting(root, &args, DIFF_LIMIT, false)?)?;
    Ok(diff_text(&output.bytes, output.truncated))
}

fn diff_repository(root: &Path, path: Option<String>, staged: bool) -> Result<String, String> {
    require_repository(root)?;
    diff_with(root, path, staged, None, false).map(|(diff, _)| diff)
}

pub(crate) fn git_diff_for_phone(root: &Path, path: Option<String>, staged: bool, full_access: bool) -> Result<(String, usize), String> {
    let result = (|| {
        require_repository(root)?;
        let prefix = if full_access { None } else { Some(untrusted_inspection_args(root)?) };
        diff_with(root, path, staged, prefix.as_deref(), true)
    })();
    if result.is_err() { forget_repository(root); }
    result
}

const PATHSPEC_CHUNK_BYTES: usize = 8 * 1024;

const DIFF_PREFIX_CONFIG: [&str; 4] = ["-c", "diff.noprefix=false", "-c", "diff.mnemonicPrefix=false"];

const DIFF_PATH_PREFIXES: [&str; 2] = ["--src-prefix=a/", "--dst-prefix=b/"];


fn pathspec_chunks(names: &[String], budget: usize) -> Vec<&[String]> {
    let (mut chunks, mut start, mut used) = (Vec::new(), 0, 0);
    for (index, name) in names.iter().enumerate() {
        let size = name.len() + 1;
        if index > start && used + size > budget {
            chunks.push(&names[start..index]);
            (start, used) = (index, 0);
        }
        used += size;
    }
    if start < names.len() {
        chunks.push(&names[start..]);
    }
    chunks
}


pub fn hard_linked(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        fs::metadata(path).is_ok_and(|meta| meta.is_file() && meta.nlink() > 1)
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        false
    }
}


fn without_hard_links(root: &Path, path: Option<&str>, staged: bool, untrusted: Option<&[String]>) -> Result<(Option<Vec<String>>, usize), String> {
    let (linked, shown): (Vec<String>, Vec<String>) = changed_names(root, path, staged, untrusted)?
        .into_iter()
        .partition(|name| hard_linked(&root.join(name)));
    Ok(if linked.is_empty() { (None, 0) } else { (Some(shown), linked.len()) })
}


fn changed_names(root: &Path, path: Option<&str>, staged: bool, untrusted: Option<&[String]>) -> Result<Vec<String>, String> {
    let mut args: Vec<&str> = DIFF_PREFIX_CONFIG.to_vec();
    args.extend(inspection_args(untrusted, &["diff", "--no-ext-diff", "--no-textconv", "--submodule=short", "--name-only", "--no-renames", "-z"]));
    if staged {
        args.push("--cached");
    }
    args.push("--");
    args.extend(path);
    let names = checked(run_git_inspecting(root, &args, STATUS_LIMIT, untrusted.is_some())?)?;
    if names.truncated {
        return Err("Git status exceeds the 1 MiB inspection limit".into());
    }
    Ok(names
        .bytes
        .split(|byte| *byte == 0)
        .filter(|name| !name.is_empty())
        .map(|name| String::from_utf8_lossy(name).into_owned())
        .collect())
}


fn diff_with(root: &Path, path: Option<String>, staged: bool, untrusted: Option<&[String]>, skip_links: bool) -> Result<(String, usize), String> {
    let target = path.as_deref().map(|path| scoped_path(root, path)).transpose()?;
    if skip_links && target.as_deref().is_some_and(hard_linked) {
        return Ok((String::new(), 1));
    }
    let (shown, mut skipped) = if skip_links { without_hard_links(root, path.as_deref(), staged, untrusted)? } else { (None, 0) };
    let mut args: Vec<&str> = DIFF_PREFIX_CONFIG.to_vec();
    args.extend(inspection_args(untrusted, &[
        "diff",
        DIFF_PATH_PREFIXES[0],
        DIFF_PATH_PREFIXES[1],
        "--no-ext-diff",
        "--no-textconv",
        "--no-color",
        "--submodule=short",
        "--unified=3",
    ]));
    if staged {
        args.push("--cached");
    }
    args.push("--");
    let mut output = match &shown {
        // Every tracked change is a hard-linked file: no tracked diff at all.
        Some(shown) if shown.is_empty() => Capture { bytes: Vec::new(), truncated: false },
        Some(shown) => {
            // In bounded chunks: the list may be long (ARG_MAX). Git sorts the names, so the
            // chunks' diffs concatenate in the same order one diff would print them.
            let mut output = Capture { bytes: Vec::new(), truncated: false };
            for chunk in pathspec_chunks(shown, PATHSPEC_CHUNK_BYTES) {
                let remaining = DIFF_LIMIT.saturating_sub(output.bytes.len());
                if remaining == 0 {
                    output.truncated = true;
                    break;
                }
                let mut chunk_args = args.clone();
                chunk_args.extend(chunk.iter().map(String::as_str));
                let part = checked(run_git_inspecting(root, &chunk_args, remaining, untrusted.is_some())?)?;
                output.bytes.extend_from_slice(&part.bytes);
                output.truncated |= part.truncated;
                if output.truncated {
                    break;
                }
            }
            output
        }
        None => {
            args.extend(path.as_deref());
            checked(run_git_inspecting(root, &args, DIFF_LIMIT, untrusted.is_some())?)?
        }
    };
    if !staged && !output.truncated {
        // `git diff` omits untracked files. Preview them without altering the index.
        let untracked = match &path {
            // A path with tracked changes can't be untracked; otherwise ask about it alone.
            Some(path) if output.bytes.is_empty() && target.as_ref().is_some_and(|t| t.is_file()) => {
                untracked_path(root, path, untrusted)?
            }
            Some(_) => vec![],
            None => status_with(root, untrusted)?
                .files
                .into_iter()
                .filter(|file| file.index == "?")
                .map(|file| file.path)
                .collect(),
        };
        for file in untracked {
            let target = scoped_path(root, &file)?;
            if !target.is_file() {
                continue;
            }
            if skip_links && hard_linked(&target) {
                skipped += 1;
                continue;
            }
            let remaining = DIFF_LIMIT.saturating_sub(output.bytes.len());
            if remaining == 0 {
                output.truncated = true;
                break;
            }
            let mut args: Vec<&str> = DIFF_PREFIX_CONFIG.to_vec();
            args.extend(untrusted.into_iter().flatten().map(String::as_str));
            args.extend(["diff", DIFF_PATH_PREFIXES[0], DIFF_PATH_PREFIXES[1], "--no-index", "--no-ext-diff", "--no-textconv", "--no-color", "--", "/dev/null", &file]);
            let result = run_git_inspecting(root, &args, remaining, untrusted.is_some())?;
            if result.status.success() || result.status.code() == Some(1) {
                output.bytes.extend_from_slice(&result.stdout.bytes);
                output.truncated |= result.stdout.truncated;
                if output.truncated {
                    break;
                }
            } else {
                checked(result)?;
            }
        }
    }
    Ok((diff_text(&output.bytes, output.truncated), skipped))
}


pub fn git_stage(root: &Path, paths: Vec<String>, staged: bool) -> Result<(), String> {
    require_repository(root)?;
    if paths.is_empty() || paths.len() > FILE_COUNT_LIMIT {
        return Err("Select between 1 and 5,000 files".into());
    }
    for path in &paths {
        let target = scoped_path(root, path)?;
        if target.is_dir() {
            return Err("Select individual files to stage or unstage".into());
        }
    }
    let mut args = if staged {
        vec!["add", "--"]
    } else {
        let head = run_git(root, &["rev-parse", "--verify", "HEAD"], 8192, false)?;
        if head.status.success() {
            vec!["reset", "--quiet", "HEAD", "--"]
        } else {
            vec!["rm", "--cached", "--ignore-unmatch", "--"]
        }
    };
    args.extend(paths.iter().map(String::as_str));
    checked(run_git(root, &args, 16 * 1024, false)?)?;
    Ok(())
}

/// Recent non-merge subjects, bounded for the optional commit-message writer.
pub fn git_recent_subjects(root: &Path, limit: usize) -> Vec<String> {
    let count = format!("-{}", limit.clamp(1, 200));
    let args = ["log", &count, "--no-merges", "--pretty=%s", "--no-color"];
    let Ok(output) = run_git_inspecting(root, &args, 8 * 1024, false) else {
        return Vec::new();
    };
    if !output.status.success() || output.stdout.truncated {
        return Vec::new();
    }
    String::from_utf8_lossy(&output.stdout.bytes)
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect()
}

pub fn git_commit(root: &Path, message: String) -> Result<String, String> {
    if message.trim().is_empty() || message.len() > 16 * 1024 || message.contains('\0') {
        return Err("Commit message must contain 1–16,384 bytes of text".into());
    }
    require_repository(root)?;
    let output = checked(run_git(root, &["commit", "-m", &message], 16 * 1024, true)?)?;
    Ok(String::from_utf8_lossy(&output.bytes).trim().to_string())
}

// Rust canonical paths use the extended Windows prefix. Git rewrites that prefix
// into an invalid //?/ path when creating a linked worktree. Simplify only where
// doing so preserves Windows path semantics; keep canonical paths in storage.
fn git_path(path: &Path) -> &Path {
    #[cfg(windows)]
    { dunce::simplified(path) }
    #[cfg(not(windows))]
    { path }
}

/// The final branch name for a worktree request: validated and prefixed with the
/// app's namespace unless it already carries a known one.
pub fn worktree_branch_name(branch: &str) -> Result<String, String> {
    let branch = branch.trim();
    if branch.is_empty()
        || branch.len() > 120
        || branch.contains("..")
        || !branch
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"/-_".contains(&c))
    {
        return Err(
            "Use a branch name with letters, numbers, hyphens, underscores, and slashes".into(),
        );
    }
    // Keep explicitly named historical branches intact when creating worktrees.
    Ok(if branch.starts_with("pandacode/")
        || branch.starts_with("kingcode/")
        || branch.starts_with("codex/")
    {
        branch.to_string()
    } else {
        format!("pandacode/{branch}")
    })
}

fn ref_exists(root: &Path, reference: &str) -> Result<bool, String> {
    let output = run_git(
        root,
        &["rev-parse", "--verify", "--quiet", reference],
        8192,
        false,
    )?;
    Ok(output.status.success())
}

fn valid_start_point(base: &str) -> bool {
    !base.is_empty()
        && base.len() <= 200
        && !base.contains("..")
        && !base.starts_with('-')
        && base
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"/-_.".contains(&c))
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Worktree {
    pub path: PathBuf,
    pub branch: String,
}

#[cfg(test)]
pub fn create_worktree(root: &Path, branch: String) -> Result<PathBuf, String> {
    create_worktree_with(root, &branch, None, false).map(|worktree| worktree.path)
}

/// Create a sibling checkout. `base` chooses the start point for a new branch;
/// `existing` checks out a branch that already exists instead of creating one.
pub fn create_worktree_with(
    root: &Path,
    branch: &str,
    base: Option<&str>,
    existing: bool,
) -> Result<Worktree, String> {
    create_worktree_for(root, branch, base, existing, Trust::Desktop)
}

pub(crate) fn create_worktree_for(
    root: &Path,
    branch: &str,
    base: Option<&str>,
    existing: bool,
    trust: Trust,
) -> Result<Worktree, String> {
    require_repository(root)?;
    refuse_untrusted_programs_for(root, trust, "create a worktree")?;
    let git = |args: &[&str], limit| git_worktree_for(root, args, limit, trust);
    let exists = |reference: &str| git(&["rev-parse", "--verify", "--quiet", reference], 8192).map(|output| output.status.success());
    let branch = worktree_branch_name(branch)?;
    checked(git(&["check-ref-format", "--branch", &branch], 8192)?)?;
    let branch_exists = exists(&format!("refs/heads/{branch}"))?;
    if existing && !branch_exists {
        return Err(format!("Branch {branch} does not exist yet. Create it instead."));
    }
    if !existing && branch_exists {
        return Err(format!(
            "Branch {branch} already exists. Use the existing branch or choose another name."
        ));
    }
    let base = match base.map(str::trim).filter(|b| !b.is_empty()) {
        Some(base) if existing => {
            return Err(format!("{base} cannot be a start point for an existing branch."))
        }
        Some(base) => {
            if !valid_start_point(base) {
                return Err("Choose a valid branch to start from.".into());
            }
            if !exists(&format!("{base}^{{commit}}"))? {
                return Err(format!("Start point {base} was not found."));
            }
            Some(base.to_string())
        }
        None => None,
    };
    let parent = root.parent().ok_or("Project has no parent directory")?;
    let name = root
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("Project name is not UTF-8")?;
    let directory = parent.join(format!("{name}-worktrees"));
    match fs::create_dir(&directory) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            let metadata = fs::symlink_metadata(&directory).map_err(|e| e.to_string())?;
            if !metadata.is_dir() || metadata.file_type().is_symlink() {
                return Err("Worktree container must be a real directory".into());
            }
        }
        Err(e) => return Err(e.to_string()),
    }
    let destination = directory.join(branch.replace('/', "-"));
    if fs::symlink_metadata(&destination).is_ok() {
        return Err("Worktree destination already exists; choose a different branch".into());
    }
    let destination_text = git_path(&destination).to_str().ok_or("Worktree path is not UTF-8")?;
    let mut args: Vec<&str> = vec!["worktree", "add"];
    if !existing {
        args.extend(["-b", &branch]);
    }
    args.extend(["--", destination_text]);
    if existing {
        args.push(&branch);
    } else if let Some(base) = &base {
        args.push(base);
    }
    checked(git(&args, 16 * 1024)?)?;
    let path = fs::canonicalize(destination).map_err(|e| e.to_string())?;
    Ok(Worktree { path, branch })
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchList {
    pub current: String,
    pub branches: Vec<String>,
    /// The repository's main branch: origin's HEAD when known, else `main` or `master`; empty when neither exists.
    pub default_branch: String,
}

fn default_branch(root: &Path, branches: &[String]) -> String {
    let remote = run_git(root, &["symbolic-ref", "--quiet", "--short", "refs/remotes/origin/HEAD"], 8192, false)
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout.bytes).trim().trim_start_matches("origin/").to_string())
        .unwrap_or_default();
    let found = [remote.as_str(), "main", "master"]
        .into_iter()
        .find(|name| !name.is_empty() && branches.iter().any(|branch| branch == name))
        .map(str::to_string);
    found.unwrap_or_default()
}

/// Check out another local branch in this checkout. Only branches that exist locally are
/// accepted, so the name can never be read as an option; Git itself refuses a switch that
/// would overwrite uncommitted changes, and that message is returned as it is.
pub fn git_switch(root: &Path, branch: &str) -> Result<BranchList, String> {
    let list = git_branches(root)?;
    if !list.branches.iter().any(|name| name == branch) {
        return Err(format!("There is no local branch named {branch}."));
    }
    if list.current != branch {
        checked(run_git(root, &["switch", branch], 64 * 1024, false)?)?;
    }
    git_branches(root)
}

fn current_branch(root: &Path) -> Result<String, String> {
    let output = run_git(root, &["symbolic-ref", "--quiet", "--short", "HEAD"], 8192, false)?;
    // A detached HEAD has no branch; that is a state, not a failure.
    Ok(if output.status.success() {
        String::from_utf8_lossy(&output.stdout.bytes).trim().to_string()
    } else {
        String::new()
    })
}

/// Local branches, most recently committed first, for choosing a start point.
pub fn git_branches(root: &Path) -> Result<BranchList, String> {
    require_repository(root)?;
    let output = checked(run_git(
        root,
        &[
            "for-each-ref",
            "--format=%(refname:short)",
            "--sort=-committerdate",
            "refs/heads/",
        ],
        256 * 1024,
        false,
    )?)?;
    let branches: Vec<String> = String::from_utf8_lossy(&output.bytes)
        .lines()
        .filter(|line| !line.is_empty())
        .take(200)
        .map(str::to_string)
        .collect();
    Ok(BranchList {
        current: current_branch(root)?,
        default_branch: default_branch(root, &branches),
        branches,
    })
}

#[derive(Debug, Default)]
struct WorktreeEntry {
    branch: Option<String>,
    prunable: bool,
}

/// The registered entry for a checkout, including one whose folder is gone.
fn worktree_entry(root: &Path, path: &Path) -> Result<Option<WorktreeEntry>, String> {
    worktree_entry_for(root, path, Trust::Desktop)
}

fn worktree_entry_for(root: &Path, path: &Path, trust: Trust) -> Result<Option<WorktreeEntry>, String> {
    let output = checked(git_worktree_for(root, &["worktree", "list", "--porcelain"], 256 * 1024, trust)?)?;
    let wanted = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let text = String::from_utf8_lossy(&output.bytes);
    for block in text.split("\n\n") {
        let mut entry = WorktreeEntry::default();
        let mut matches = false;
        for line in block.lines() {
            if let Some(listed) = line.strip_prefix("worktree ") {
                let listed = Path::new(listed);
                // Deleted checkouts cannot be canonicalized. Git reports ordinary
                // Windows paths while stored canonical paths retain the \\?\ prefix.
                matches = git_path(listed) == git_path(path)
                    || fs::canonicalize(listed).is_ok_and(|resolved| resolved == wanted);
            } else if let Some(reference) = line.strip_prefix("branch ") {
                entry.branch = Some(
                    reference
                        .strip_prefix("refs/heads/")
                        .unwrap_or(reference)
                        .to_string(),
                );
            } else if line.starts_with("prunable") {
                entry.prunable = true;
            }
        }
        if matches {
            return Ok(Some(entry));
        }
    }
    Ok(None)
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeStatus {
    pub exists: bool,
    pub branch: String,
    pub changes: u32,
    pub clean: bool,
    pub has_upstream: bool,
    pub ahead: u32,
    pub merged: bool,
}

/// A truncated status is incomplete, even when no full changed entry was retained.
fn worktree_change_summary(status: &Capture) -> (u32, bool) {
    let changes = status
        .bytes
        .split(|byte| *byte == 0)
        .filter(|entry| !entry.is_empty())
        .count() as u32;
    (changes, changes == 0 && !status.truncated)
}

/// Everything the cleanup offer needs in one round trip.
pub fn worktree_status(
    main: &Path,
    path: &Path,
    stored_branch: Option<&str>,
) -> Result<WorktreeStatus, String> {
    let exists = path.is_dir() && path.join(".git").is_file();
    if !exists {
        let branch = stored_branch
            .map(str::to_string)
            .or_else(|| worktree_entry(main, path).ok().flatten().and_then(|e| e.branch))
            .unwrap_or_default();
        return Ok(WorktreeStatus {
            exists: false,
            branch,
            changes: 0,
            clean: true,
            has_upstream: false,
            ahead: 0,
            merged: false,
        });
    }
    let mut branch = current_branch(path)?;
    if branch.is_empty() {
        branch = stored_branch.unwrap_or_default().to_string();
    }
    let status = checked(run_git(
        path,
        &["status", "--porcelain=v1", "-z", "--untracked-files=all"],
        STATUS_LIMIT,
        false,
    )?)?;
    let (changes, clean) = worktree_change_summary(&status);
    let has_upstream = run_git(
        path,
        &["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{upstream}"],
        8192,
        false,
    )?
    .status
    .success();
    let ahead = if has_upstream {
        let output = checked(run_git(
            path,
            &["rev-list", "--count", "@{upstream}..HEAD"],
            8192,
            false,
        )?)?;
        if output.truncated {
            return Err("Could not read worktree publication status.".into());
        }
        String::from_utf8_lossy(&output.bytes)
            .trim()
            .parse()
            .map_err(|_| "Could not read worktree publication status.".to_string())?
    } else {
        0
    };
    let merged = !branch.is_empty()
        && run_git(
            main,
            &["merge-base", "--is-ancestor", &branch, "HEAD"],
            8192,
            false,
        )?
        .status
        .success();
    Ok(WorktreeStatus {
        exists: true,
        branch,
        changes,
        clean,
        has_upstream,
        ahead,
        merged,
    })
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeMerge {
    pub branch: String,
    pub target: String,
    /// Commits the target gained; 0 when it already had the branch's work.
    pub commits: u32,
    /// The branch the project checkout was on before it moved to the target.
    pub switched_from: Option<String>,
}

fn tracked_changes(root: &Path) -> Result<bool, String> {
    let status = checked(run_git(root, &["status", "--porcelain=v1", "--untracked-files=no"], STATUS_LIMIT, false)?)?;
    Ok(!status.bytes.is_empty())
}

/// Merge a worktree's committed branch into the repository's main branch, in the
/// project's own checkout. Refuses uncommitted work on either side, and a conflict
/// aborts the merge so neither checkout is left half-merged.
pub fn merge_worktree(main: &Path, path: &Path) -> Result<WorktreeMerge, String> {
    require_repository(main)?;
    if !(path.is_dir() && path.join(".git").is_file()) {
        return Err("The worktree folder is missing; recreate it first.".into());
    }
    let branch = current_branch(path)?;
    if branch.is_empty() || branch.starts_with('-') {
        return Err("The worktree is not on a branch, so there is nothing to merge.".into());
    }
    let uncommitted = checked(run_git(path, &["status", "--porcelain=v1", "--untracked-files=all"], STATUS_LIMIT, false)?)?;
    if !uncommitted.bytes.is_empty() {
        return Err("The worktree has uncommitted changes. Commit or discard them first; only committed work is merged.".into());
    }
    let list = git_branches(main)?;
    let target = list.default_branch.clone();
    if target.is_empty() {
        return Err("This repository has no main branch to merge into.".into());
    }
    if target == branch {
        return Err(format!("The worktree is already on {target}."));
    }
    if tracked_changes(main)? {
        return Err(format!("The project checkout has uncommitted changes. Commit or stash them there before merging into {target}."));
    }
    let count = checked(run_git(main, &["rev-list", "--count", &format!("{target}..{branch}")], 8192, false)?)?;
    let commits = String::from_utf8_lossy(&count.bytes).trim().parse().unwrap_or(0);
    let switched_from = (list.current != target).then(|| list.current.clone());
    if switched_from.is_some() {
        checked(run_git(main, &["switch", &target], 64 * 1024, false)?)?;
    }
    if commits > 0 {
        let merged = run_git(main, &["merge", "--no-edit", &branch], 64 * 1024, true)?;
        if !merged.status.success() {
            let conflicts = run_git(main, &["diff", "--name-only", "--diff-filter=U"], 64 * 1024, false)
                .map(|output| String::from_utf8_lossy(&output.stdout.bytes).lines().map(str::to_string).collect::<Vec<_>>())
                .unwrap_or_default();
            let _ = run_git(main, &["merge", "--abort"], 8192, false);
            if let Some(previous) = switched_from.as_deref().filter(|name| !name.is_empty()) {
                let _ = run_git(main, &["switch", previous], 64 * 1024, false);
            }
            return Err(if conflicts.is_empty() {
                checked(merged).err().unwrap_or_else(|| "Git could not merge the branch.".into())
            } else {
                format!(
                    "Merging {branch} into {target} conflicts in {}. Nothing was changed; merge {target} into the worktree, resolve it there, and try again.",
                    conflicts.join(", ")
                )
            });
        }
    }
    Ok(WorktreeMerge { branch, target, commits, switched_from })
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeRemoval {
    pub removed: bool,
    pub branch: String,
    pub branch_deleted: bool,
    pub note: String,
}

/// Remove a checkout without force: Git refuses when work would be lost.
pub fn remove_worktree(
    main: &Path,
    path: &Path,
    stored_branch: Option<&str>,
    delete_branch: bool,
) -> Result<WorktreeRemoval, String> {
    remove_worktree_for(main, path, stored_branch, delete_branch, Trust::Desktop)
}

pub(crate) fn remove_worktree_for(
    main: &Path,
    path: &Path,
    stored_branch: Option<&str>,
    delete_branch: bool,
    trust: Trust,
) -> Result<WorktreeRemoval, String> {
    require_repository(main)?;
    if path == main {
        return Err("The main checkout cannot be removed.".into());
    }
    refuse_untrusted_programs_for(main, trust, "remove a worktree")?;
    if path.is_dir() && path.join(".git").is_file() {
        refuse_untrusted_programs_for(path, trust, "remove a worktree")?;
    }
    let git = |args: &[&str], limit| git_worktree_for(main, args, limit, trust);
    let entry = worktree_entry_for(main, path, trust)?;
    let branch = stored_branch
        .map(str::to_string)
        .or_else(|| entry.as_ref().and_then(|e| e.branch.clone()))
        .unwrap_or_default();
    let present = path.is_dir();
    if present {
        if entry.is_none() {
            return Err("This folder is not a worktree of the project.".into());
        }
        let path_text = git_path(path).to_str().ok_or("Worktree path is not UTF-8")?;
        checked(git(&["worktree", "remove", "--", path_text], 16 * 1024)?)?;
    }
    checked(git(&["worktree", "prune"], 16 * 1024)?)?;
    let mut note = String::new();
    let mut branch_deleted = false;
    if delete_branch && !branch.is_empty() {
        match checked(git(&["branch", "-d", &branch], 16 * 1024)?) {
            Ok(_) => branch_deleted = true,
            Err(message) => {
                note = format!(
                    "Branch {branch} was kept: {}",
                    message.lines().next().unwrap_or("it is not fully merged")
                );
            }
        }
    }
    Ok(WorktreeRemoval {
        removed: present,
        branch,
        branch_deleted,
        note,
    })
}

/// Check the branch out again at the same path after its folder disappeared.
pub fn recreate_worktree(
    main: &Path,
    path: &Path,
    stored_branch: Option<&str>,
) -> Result<PathBuf, String> {
    require_repository(main)?;
    if path.exists() {
        return Err("The worktree folder already exists.".into());
    }
    let entry = worktree_entry(main, path)?;
    let branch = stored_branch
        .map(str::to_string)
        .or_else(|| entry.and_then(|e| e.branch))
        .ok_or("The worktree's branch is unknown; create a new worktree instead.")?;
    if !ref_exists(main, &format!("refs/heads/{branch}"))? {
        return Err(format!("Branch {branch} no longer exists; create a new worktree instead."));
    }
    checked(run_git(main, &["worktree", "prune"], 16 * 1024, false)?)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let path_text = git_path(path).to_str().ok_or("Worktree path is not UTF-8")?;
    checked(run_git(
        main,
        &["worktree", "add", "--", path_text, &branch],
        16 * 1024,
        false,
    )?)?;
    fs::canonicalize(path).map_err(|e| e.to_string())
}

/// Publish the checkout's branch to its remote, creating the upstream link.
pub fn git_push(root: &Path) -> Result<String, String> {
    require_repository(root)?;
    let branch = current_branch(root)?;
    if branch.is_empty() {
        return Err("Check out a branch before pushing.".into());
    }
    let remotes = checked(run_git(root, &["remote"], 8192, false)?)?;
    let remotes = String::from_utf8_lossy(&remotes.bytes);
    let remote = remotes
        .lines()
        .find(|name| *name == "origin")
        .or_else(|| remotes.lines().next())
        .ok_or("Add a Git remote before pushing.")?
        .to_string();
    let output = run_git_bounded(
        root,
        &["push", "--set-upstream", &remote, &format!("{branch}:{branch}")],
        64 * 1024,
        true,
        Duration::from_secs(180),
    )?;
    let combined = String::from_utf8_lossy(&output.stderr.bytes).trim().to_string();
    if !output.status.success() {
        return Err(if combined.is_empty() {
            "Git push failed".into()
        } else {
            combined
        });
    }
    Ok(combined)
}

/// Resolve app-created sibling chains to a registered main checkout. Every link
/// must use the historical layout and belong to the same Git common directory.
pub fn legacy_worktree_parent(path: &Path, registered: &[PathBuf]) -> Option<PathBuf> {
    let mut checkout = path.canonicalize().ok()?;
    let common = linked_worktree_common(&checkout)?;
    // Bound filesystem/Git discovery for malformed or unusually deep layouts.
    for _ in 0..16 {
        let leaf = checkout.file_name()?.to_str()?;
        // Existing installations may still have either historical prefix on disk.
        if !leaf.starts_with("pandacode-")
            && !leaf.starts_with("kingcode-")
            && !leaf.starts_with("codex-")
        {
            return None;
        }
        let container = checkout.parent()?;
        let name = container
            .file_name()?
            .to_str()?
            .strip_suffix("-worktrees")?;
        let parent = container.parent()?.join(name).canonicalize().ok()?;
        if registered.contains(&parent) && parent.join(".git").is_dir() {
            return (common == parent.join(".git").canonicalize().ok()?).then_some(parent);
        }
        // A v4 upgrade may already have folded the intermediate project into
        // its repository. Its on-disk checkout still proves the original chain.
        if linked_worktree_common(&parent)? != common {
            return None;
        }
        checkout = parent;
    }
    None
}

fn linked_worktree_common(path: &Path) -> Option<PathBuf> {
    if !fs::symlink_metadata(path.join(".git")).ok()?.is_file() {
        return None;
    }
    let common = checked(
        run_git(
            path,
            &["rev-parse", "--path-format=absolute", "--git-common-dir"],
            8192,
            false,
        )
        .ok()?,
    )
    .ok()?;
    if common.truncated {
        return None;
    }
    fs::canonicalize(
        std::str::from_utf8(&common.bytes)
            .ok()?
            .trim_end_matches('\n'),
    )
    .ok()
}

/// Directory entries one listing reads; a larger folder shows a partial listing.
const LIST_ENTRIES: usize = 200_000;
/// Symlinks one listing resolves; the listing shows 500 rows, so more could never all appear.
const LIST_LINK_CHECKS: usize = 2_000;

pub fn list_files(root: &Path, path: Option<String>) -> Result<Vec<FileEntry>, String> {
    list_directory(root, path, LIST_ENTRIES, LIST_LINK_CHECKS)
}

fn list_directory(
    root: &Path,
    path: Option<String>,
    entries: usize,
    mut link_checks: usize,
) -> Result<Vec<FileEntry>, String> {
    let directory = match path.as_deref() {
        None | Some("") => root.to_path_buf(),
        Some(path) => scoped_path(root, path)?,
    };
    // Retain only the first 500 sorted entries even in very large directories.
    let mut names = BinaryHeap::new();
    for entry in fs::read_dir(directory).map_err(|e| e.to_string())?.take(entries) {
        let entry = entry.map_err(|e| e.to_string())?;
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        if name == ".git" {
            continue;
        }
        let relative_path = entry.path();
        let relative_path = relative_path
            .strip_prefix(root)
            .map_err(|_| "Path is outside project")?;
        let relative = relative_path
            .components()
            .map(|part| part.as_os_str().to_str().ok_or("Filename is not UTF-8"))
            .collect::<Result<Vec<_>, _>>()?
            .join("/");
        // Entries can disappear during enumeration.
        let kind = match entry.file_type() {
            Ok(kind) => kind,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(format!("Cannot inspect {relative}: {e}")),
        };
        // Only a link can leave the already verified folder. Resolving every entry opens a
        // handle per file on Windows, which security software and cloud drives make slow.
        let is_dir = if kind.is_symlink() {
            if link_checks == 0 {
                continue;
            }
            link_checks -= 1;
            match resolve_scoped_path(root, &relative) {
                Ok(target) => target.is_dir(),
                Err(PathError::Rejected(_)) => continue,
                // Dangling links are omitted too.
                Err(PathError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => return Err(format!("Cannot inspect {relative}: {error}")),
            }
        } else {
            kind.is_dir()
        };
        names.push((!is_dir, name, relative));
        if names.len() > 500 {
            names.pop();
        }
    }
    Ok(names
        .into_sorted_vec()
        .into_iter()
        .map(|(file, name, path)| FileEntry {
            name,
            path,
            is_dir: !file,
        })
        .collect())
}

/// Largest image an agent's question may show inline.
const IMAGE_LIMIT: u64 = 8 * 1024 * 1024;

/// An image in the workspace as a `data:` URL, so an agent's question can show it inline.
/// Only image types, only inside the project, and bounded in size.
pub fn image_data_url(root: &Path, path: &str) -> Result<String, String> {
    use base64::Engine;
    let target = scoped_path(root, path)?;
    let mime = match target.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).as_deref() {
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("svg") => "image/svg+xml",
        _ => return Err("Only PNG, JPEG, GIF, WebP and SVG images can be shown".into()),
    };
    // Before opening: opening a FIFO blocks until a writer appears, and a device never ends.
    if !fs::metadata(&target).map_err(|e| e.to_string())?.is_file() {
        return Err("The image is missing or larger than 8 MB".into());
    }
    let file = File::open(&target).map_err(|e| e.to_string())?;
    let metadata = file.metadata().map_err(|e| e.to_string())?;
    if !metadata.is_file() || metadata.len() > IMAGE_LIMIT {
        return Err("The image is missing or larger than 8 MB".into());
    }
    let mut bytes = Vec::new();
    file.take(IMAGE_LIMIT + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    Ok(format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes)))
}

pub fn read_file(root: &Path, path: String) -> Result<String, String> {
    let target = scoped_path(root, &path)?;
    let metadata = fs::metadata(&target).map_err(|e| e.to_string())?;
    if !metadata.is_file() {
        return Err("Only regular text files can be previewed".into());
    }
    let file = File::open(target).map_err(|e| e.to_string())?;
    let metadata = file.metadata().map_err(|e| e.to_string())?;
    if !metadata.is_file() {
        return Err("Only regular text files can be previewed".into());
    }
    if metadata.len() > FILE_LIMIT as u64 {
        return Err("File exceeds the 128 KiB preview limit".into());
    }
    let mut bytes = Vec::new();
    file.take(FILE_LIMIT as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > FILE_LIMIT {
        return Err("File exceeds the 128 KiB preview limit".into());
    }
    if bytes.contains(&0) {
        return Err("Binary files cannot be previewed as text".into());
    }
    String::from_utf8(bytes).map_err(|_| "File is not UTF-8 text".into())
}

/// Largest PDF, Word, spreadsheet or image file the viewer will open.
const DOCUMENT_LIMIT: u64 = 64 * 1024 * 1024;

/// The bytes of a PDF, Word, spreadsheet or image file for the viewer, which renders it in the window.
/// Only those types, only inside the project, and bounded in size.
pub fn read_document_bytes(root: &Path, path: &str) -> Result<Vec<u8>, String> {
    let target = scoped_path(root, path)?;
    // A link named report.pdf must not reach another kind of file, such as .git/config.
    let resolved = fs::canonicalize(&target).map_err(|e| e.to_string())?;
    let document = |file: &Path| {
        let extension = file.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase);
        matches!(extension.as_deref(), Some("pdf" | "docx" | "xlsx" | "xlsm" | "xls" | "ods" | "png" | "jpg" | "jpeg" | "gif" | "webp" | "avif" | "bmp" | "ico" | "svg"))
    };
    let inside = fs::canonicalize(root).ok().and_then(|base| resolved.strip_prefix(base).ok().map(Path::to_path_buf));
    let in_git = inside.is_none_or(|relative| relative.components().any(|part| part.as_os_str() == ".git"));
    if !document(&target) || !document(&resolved) || in_git {
        return Err("Only PDF, Word (.docx), spreadsheet and image files can be shown".into());
    }
    if !fs::metadata(&resolved).map_err(|e| e.to_string())?.is_file() {
        return Err("The file is missing or larger than 64 MB".into());
    }
    let file = File::open(&resolved).map_err(|e| e.to_string())?;
    let metadata = file.metadata().map_err(|e| e.to_string())?;
    if !metadata.is_file() || metadata.len() > DOCUMENT_LIMIT {
        return Err("The file is missing or larger than 64 MB".into());
    }
    let mut bytes = Vec::new();
    file.take(DOCUMENT_LIMIT + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > DOCUMENT_LIMIT {
        return Err("The file is missing or larger than 64 MB".into());
    }
    Ok(bytes)
}

pub(crate) fn read_regular(path: &Path, limit: u64) -> std::io::Result<Vec<u8>> {
    read_bounded_file(path, limit, false)
}

/// [`read_regular`] that follows a symlink to a regular file (a symlinked `AGENTS.md` or a
/// dotfiles `~/.claude/CLAUDE.md`), for callers that never send the content anywhere; a link to
/// `/dev/zero` or a FIFO is still refused on the opened handle.
pub(crate) fn read_regular_target(path: &Path, limit: u64) -> std::io::Result<Vec<u8>> {
    read_bounded_file(path, limit, true)
}

fn read_bounded_file(path: &Path, limit: u64, follow: bool) -> std::io::Result<Vec<u8>> {
    use std::io::{Error, ErrorKind};
    let not_regular = || Error::new(ErrorKind::InvalidInput, "not a regular file");
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(if follow { libc::O_NONBLOCK } else { libc::O_NOFOLLOW | libc::O_NONBLOCK });
    }
    #[cfg(not(unix))]
    if !follow && fs::symlink_metadata(path)?.file_type().is_symlink() {
        return Err(not_regular());
    }
    let file = match options.open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Err(e),
        // ELOOP: the final component is a symlink; ENXIO: a socket.
        Err(e) => return Err(Error::new(ErrorKind::InvalidInput, e)),
    };
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(not_regular());
    }
    let too_large = || Error::new(ErrorKind::InvalidData, "file too large");
    if meta.len() > limit {
        return Err(too_large());
    }
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(too_large());
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    #[test]
    fn phone_diffs_leave_out_hard_linked_files() {
        let f = Fixture::new(true);
        let secret = f.base.join("id_rsa");
        fs::write(&secret, "PRIVATE KEY MATERIAL\n").unwrap();
        fs::write(f.root.join("tracked.txt"), "one\n").unwrap();
        fs::write(f.root.join("plain.txt"), "one\n").unwrap();
        f.git(&["add", "tracked.txt", "plain.txt"]);
        f.git(&["-c", "core.hooksPath=/dev/null", "commit", "-m", "Tracked"]);
        // Untracked: a hard link named like a note; tracked: a file swapped for a hard link.
        fs::hard_link(&secret, f.root.join("notes.txt")).unwrap();
        fs::remove_file(f.root.join("tracked.txt")).unwrap();
        fs::hard_link(&secret, f.root.join("tracked.txt")).unwrap();
        fs::write(f.root.join("plain.txt"), "two\n").unwrap();
        fs::write(f.root.join("fresh.txt"), "new\n").unwrap();
        for full_access in [false, true] {
            let (diff, skipped) = git_diff_for_phone(&f.root, None, false, full_access).unwrap();
            assert!(!diff.contains("PRIVATE KEY"), "{diff}");
            assert!(!diff.contains("notes.txt") && !diff.contains("tracked.txt"), "{diff}");
            assert!(diff.contains("+two") && diff.contains("fresh.txt"), "other files still show: {diff}");
            assert_eq!(skipped, 2);
            for path in ["notes.txt", "tracked.txt"] {
                assert_eq!(git_diff_for_phone(&f.root, Some(path.into()), false, full_access).unwrap(), (String::new(), 1), "{path}");
            }
        }
        f.git(&["add", "tracked.txt", "notes.txt"]);
        let (staged, skipped) = git_diff_for_phone(&f.root, None, true, false).unwrap();
        assert!(!staged.contains("PRIVATE KEY") && skipped == 2, "{staged}");
        // Every tracked change linked: nothing but the remaining untracked file.
        let (only, _) = git_diff_for_phone(&f.root, None, true, true).unwrap();
        assert!(only.is_empty(), "{only}");
        let (desktop, skipped) = diff_with(&f.root, None, false, None, false).unwrap();
        assert_eq!(skipped, 0, "the desktop's own diff is unchanged");
        assert!(desktop.contains("+two"), "{desktop}");
    }

    #[cfg(unix)]
    #[test]
    fn status_with_hooks_skipped_switches_off_the_checkouts_filters() {
        let f = Fixture::new(true);
        fs::write(f.root.join("tracked.txt"), "one").unwrap();
        git_stage(&f.root, vec!["tracked.txt".into()], true).unwrap();
        git_commit(&f.root, "Tracked".into()).unwrap();
        let marker = f.base.join("filter-ran");
        fs::write(f.root.join(".gitattributes"), "*.txt filter=x\n").unwrap();
        f.git(&["config", "filter.x.clean", &format!("touch '{}'; cat", marker.display())]);
        f.git(&["config", "filter.x.required", "true"]);
        // Same size, older mtime: status must hash the file, through its clean filter.
        let touch = |file: &Path| assert!(Command::new("touch").args(["-t", "200001010000"]).arg(file).status().unwrap().success());
        touch(&f.root.join("tracked.txt"));
        let status = git_status_for_phone(&f.root, false).unwrap();
        assert!(status.is_repo && status.files.iter().any(|file| file.path == ".gitattributes"));
        assert!(!marker.exists(), "no filter ran");
        // The desktop's status (the user's own config) does run it: the check above means something.
        git_status(&f.root).unwrap();
        assert!(marker.exists(), "the fixture reaches the clean filter");
        assert_eq!(filter_name("filter.a.b.clean\nx").as_deref(), Some("a.b"));
        assert_eq!(filter_name("Filter.Up.smudge").as_deref(), Some("Up"));
        assert!(filter_name("diff.x.textconv\ny").is_none());
        // An allowlisted checkout gets the plain status.
        let plain = Fixture::new(true);
        assert!(git_status_for_phone(&plain.root, false).unwrap().is_repo);
    }

    #[cfg(unix)]
    #[test]
    fn phone_diffs_with_many_paths_run_in_chunks() {
        let f = Fixture::new(true);
        let secret = f.base.join("id_rsa");
        fs::write(&secret, "PRIVATE KEY MATERIAL\n").unwrap();
        // Enough names that one command line would exceed a chunk several times over.
        let names: Vec<String> = (0..400).map(|i| format!("dir/{}-{i:04}.txt", "n".repeat(60))).collect();
        assert!(names.iter().map(|name| name.len() + 1).sum::<usize>() > 3 * PATHSPEC_CHUNK_BYTES);
        fs::create_dir_all(f.root.join("dir")).unwrap();
        for name in &names {
            fs::write(f.root.join(name), "one\n").unwrap();
        }
        fs::write(f.root.join("linked.txt"), "one\n").unwrap();
        f.git(&["add", "."]);
        f.git(&["-c", "core.hooksPath=/dev/null", "commit", "-m", "Many"]);
        for name in &names {
            fs::write(f.root.join(name), "two\n").unwrap();
        }
        fs::remove_file(f.root.join("linked.txt")).unwrap();
        fs::hard_link(&secret, f.root.join("linked.txt")).unwrap();
        let (diff, skipped) = git_diff_for_phone(&f.root, None, false, false).unwrap();
        assert_eq!(skipped, 1);
        assert!(!diff.contains("PRIVATE KEY") && !diff.contains("linked.txt"));
        let headers: Vec<&str> = diff.lines().filter(|line| line.starts_with("diff --git ")).collect();
        assert_eq!(headers.len(), names.len(), "every other file, once");
        let expected: Vec<String> = names.iter().map(|name| format!("diff --git a/{name} b/{name}")).collect();
        assert_eq!(headers, expected, "in Git's order");
    }

    #[test]
    fn pathspec_chunks_keep_order_within_the_budget() {
        let names: Vec<String> = ["aaaa", "bbbb", "cccc", "dddddddddddd", "e"].map(String::from).to_vec();
        let chunks = pathspec_chunks(&names, 10);
        assert_eq!(chunks, [&names[0..2], &names[2..3], &names[3..4], &names[4..5]]);
        assert_eq!(chunks.concat(), names, "every name once, in order");
        assert!(pathspec_chunks(&[], 10).is_empty());
        assert_eq!(pathspec_chunks(&names, 1 << 20), [&names[..]]);
    }

    use super::*;
    use std::{fs, process::Command};

    #[cfg(unix)]
    #[test]
    fn guarded_process_reaps_the_child_after_cancellation() {
        let fixture = Fixture::new(false);
        let pid_file = fixture.root.join("pid");
        let mut command = Command::new("sh");
        command.args(["-c", "printf %s \"$$\" > \"$1\"; exec sleep 60", "fixture"]).arg(&pid_file);
        // The pid marker drives the cancel; the deadline is only a generous ceiling.
        let error = run_process_with_input_until(command, "Fixture", 1024, Instant::now() + Duration::from_secs(30), None, &|| {
            if fs::read_to_string(&pid_file).is_ok_and(|text| !text.is_empty()) {
                return Err("fixture canceled".into());
            }
            Ok(())
        }).err().unwrap();
        assert_eq!(error.message, "fixture canceled");
        let pid: i32 = fs::read_to_string(pid_file).unwrap().parse().unwrap();
        assert_ne!(unsafe { libc::kill(pid, 0) }, 0, "the child was still alive");
    }

    #[cfg(unix)]
    #[test]
    fn guarded_process_keeps_output_printed_before_it_was_stopped() {
        let fixture = Fixture::new(false);
        let ready = fixture.root.join("ready");
        // The marker is written after both lines, so the stop always comes after them.
        let script = "printf 'step 1'; printf warn >&2; : > \"$1\"; exec sleep 30";
        let command = || {
            let mut command = Command::new("sh");
            command.args(["-c", script, "fixture"]).arg(&ready);
            command
        };
        let canceled = run_process_with_input_until(command(), "Fixture", 1024, Instant::now() + Duration::from_secs(20), None, &|| {
            if ready.exists() {
                return Err("fixture canceled".into());
            }
            Ok(())
        }).err().unwrap();
        assert_eq!(canceled.message, "fixture canceled");
        assert_eq!((canceled.stdout.bytes.as_slice(), canceled.stderr.bytes.as_slice()), (&b"step 1"[..], &b"warn"[..]));

        // At the deadline instead. Once the child runs, the guard holds the wait loop until the
        // marker says both lines were written, so a slow start cannot beat the deadline.
        fs::remove_file(&ready).unwrap();
        let start = Instant::now();
        let spawned = std::sync::atomic::AtomicBool::new(false);
        let deadlined = run_process_with_input_until(command(), "Fixture", 1024, start + Duration::from_secs(1), None, &|| {
            if spawned.swap(true, std::sync::atomic::Ordering::SeqCst) {
                while !ready.exists() && start.elapsed() < Duration::from_secs(30) {
                    thread::sleep(Duration::from_millis(10));
                }
            }
            Ok(())
        }).err().unwrap();
        assert!(deadlined.message.contains("timed out"), "{}", deadlined.message);
        assert_eq!((deadlined.stdout.bytes.as_slice(), deadlined.stderr.bytes.as_slice()), (&b"step 1"[..], &b"warn"[..]));
        assert!(start.elapsed() < Duration::from_secs(30), "the 30 s sleep was not stopped");
    }

    #[cfg(unix)]
    #[test]
    fn guarded_process_keeps_a_finished_process_output_when_stopped_while_draining() {
        let fixture = Fixture::new(false);
        let pid_file = fixture.root.join("pid");
        // The leader exits; a background sleep keeps both pipes open, so the drain is waiting.
        let script = "printf out; printf err >&2; sleep 60 & printf %s \"$$\" > \"$1\"; exit 0";
        let mut command = Command::new("sh");
        command.args(["-c", script, "fixture"]).arg(&pid_file);
        let start = Instant::now();
        // Cancel only once the leader is reaped (a zombie still answers signal 0): after exit.
        let stopped = run_process_with_input_until(command, "Fixture", 1024, start + Duration::from_secs(30), None, &|| {
            let reaped = fs::read_to_string(&pid_file).ok().and_then(|text| text.parse::<i32>().ok()).is_some_and(|pid| unsafe { libc::kill(pid, 0) } != 0);
            if reaped { Err("fixture canceled".into()) } else { Ok(()) }
        }).err().unwrap();
        assert_eq!(stopped.message, "fixture canceled");
        assert_eq!((stopped.stdout.bytes.as_slice(), stopped.stderr.bytes.as_slice()), (&b"out"[..], &b"err"[..]));
        assert!(start.elapsed() < Duration::from_secs(30), "the background sleep was not stopped");
    }

    #[cfg(unix)]
    #[test]
    fn guarded_process_obeys_its_absolute_deadline() {
        let mut command = Command::new("sleep");
        command.arg("30");
        let start = Instant::now();
        let error = run_process_with_input_until(command, "Fixture", 1024, start + Duration::from_millis(100), None, &|| Ok(())).err().unwrap();
        assert!(error.message.contains("timed out"));
        // Far below the 30 s sleep, with room for a loaded machine.
        assert!(start.elapsed() < Duration::from_secs(10));
    }

    #[cfg(unix)]
    #[test]
    fn run_process_drains_large_output_and_feeds_stdin() {
        let started = Instant::now();
        let mut flood = Command::new("sh");
        flood.args(["-c", "head -c 300000 /dev/zero; head -c 100000 /dev/zero >&2"]);
        let output = run_process(flood, "sh", 1 << 20, Duration::from_secs(20)).unwrap();
        assert!(output.status.success() && output.stdout.bytes.len() == 300_000);
        assert!(output.stderr.truncated && started.elapsed() < Duration::from_secs(10));
        let input = vec![b'x'; 200_000];
        let output = run_process_with_input(Command::new("cat"), "cat", 1 << 20, Duration::from_secs(20), Some(&input)).unwrap();
        assert!(output.status.success() && output.stdout.bytes == input);
        let mut sleeper = Command::new("sh");
        sleeper.args(["-c", "sleep 30"]);
        let err = run_process_with_input(sleeper, "sh", 1024, Duration::from_millis(200), None).err().unwrap();
        assert!(err.contains("timed out"));
    }

    #[test]
    fn compare_lists_commits_and_files_against_a_base() {
        let f = Fixture::new(true);
        fs::write(f.root.join("a.txt"), "one\n").unwrap();
        f.git(&["add", "--all"]);
        f.git(&["-c", "core.hooksPath=/dev/null", "commit", "-q", "-m", "Base"]);
        let base = current_branch(&f.root).unwrap();
        f.git(&["checkout", "-q", "-b", "feature"]);
        fs::write(f.root.join("b.txt"), "b\n").unwrap();
        f.git(&["add", "--all"]);
        f.git(&["-c", "core.hooksPath=/dev/null", "commit", "-q", "-m", "Add b"]);
        fs::write(f.root.join("a.txt"), "two\n").unwrap();
        f.git(&["add", "--all"]);
        f.git(&["-c", "core.hooksPath=/dev/null", "commit", "-q", "-m", "Change a"]);
        let all = git_compare(&f.root, &base, None).unwrap();
        assert_eq!(all.commits.iter().map(|c| c.subject.as_str()).collect::<Vec<_>>(), ["Change a", "Add b"]);
        assert_eq!(all.files.iter().map(|file| (file.path.as_str(), file.index.as_str())).collect::<Vec<_>>(), [("a.txt", "M"), ("b.txt", "A")]);
        let one = git_compare(&f.root, &base, Some(&all.commits[1].hash)).unwrap();
        assert_eq!(one.files.len(), 1);
        assert!(git_compare_diff(&f.root, &base, Some(&all.commits[1].hash), "b.txt").unwrap().contains("+b"));
        assert!(git_compare_diff(&f.root, &base, None, "a.txt").unwrap().contains("+two"));
        assert!(git_compare(&f.root, "--output=x", None).is_err());
        let base_commit = checked(run_git_inspecting(&f.root, &["rev-parse", &base], 8192, false).unwrap()).unwrap();
        let base_hash = String::from_utf8_lossy(&base_commit.bytes).trim().to_string();
        assert!(git_compare(&f.root, &base, Some(&base_hash)).is_err());
        assert!(git_compare_diff(&f.root, &base, Some(&base_hash), "a.txt").is_err());
        assert!(git_compare(&f.root, &base, Some("--help")).is_err());
        assert!(git_compare_diff(&f.root, &base, None, "../outside.txt").is_err());
        fs::write(f.root.join("[x].txt"), "literal\n").unwrap();
        fs::write(f.root.join("x.txt"), "different\n").unwrap();
        f.git(&["add", "--all"]);
        f.git(&["-c", "core.hooksPath=/dev/null", "commit", "-q", "-m", "Literal paths"]);
        let literal = git_compare_diff(&f.root, &base, None, "[x].txt").unwrap();
        assert!(literal.contains("+literal") && !literal.contains("+different"));
    }

    struct Fixture {
        base: PathBuf,
        root: PathBuf,
    }
    impl Fixture {
        fn new(repo: bool) -> Self {
            let base =
                std::env::temp_dir().join(format!("pandacode-workspace-{}", uuid::Uuid::new_v4()));
            let root = base.join("project");
            fs::create_dir_all(&root).unwrap();
            let this = Self {
                base: fs::canonicalize(base).unwrap(),
                root: fs::canonicalize(root).unwrap(),
            };
            if repo {
                this.git(&["init", "-b", "main"]);
                this.git(&["config", "user.name", "Workspace Tests"]);
                this.git(&["config", "user.email", "workspace@example.invalid"]);
                this.git(&["config", "commit.gpgSign", "false"]);
                this.git(&[
                    "-c",
                    "core.hooksPath=/dev/null",
                    "commit",
                    "--allow-empty",
                    "-m",
                    "Initial",
                ]);
            }
            this
        }
        fn git(&self, args: &[&str]) {
            let result = Command::new("git")
                .arg("-C")
                .arg(git_path(&self.root))
                .args(args.iter().map(|arg| git_path(Path::new(arg))))
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.base);
        }
    }

    #[cfg(windows)]
    #[test]
    fn scoped_write_atomically_replaces_and_creates_files() {
        let f = Fixture::new(false);
        fs::create_dir_all(f.root.join("src")).unwrap();
        fs::write(f.root.join("src/allowed.txt"), "before").unwrap();

        validate_scoped_write_path(&f.root, "src/allowed.txt").unwrap();
        write_scoped_text_file(&f.root, "src/allowed.txt", "after").unwrap();
        write_scoped_text_file(&f.root, "src/new.txt", "created").unwrap();

        assert_eq!(fs::read_to_string(f.root.join("src/allowed.txt")).unwrap(), "after");
        assert_eq!(fs::read_to_string(f.root.join("src/new.txt")).unwrap(), "created");
    }

    #[cfg(windows)]
    fn set_test_file_dacl(file: &File, sddl: &str) -> Result<(), std::io::Error> {
        use std::{ffi::c_void, os::windows::io::AsRawHandle};
        use windows::Win32::Foundation::HANDLE;

        const SDDL_REVISION_1: u32 = 1;
        const SE_FILE_OBJECT: u32 = 1;
        const DACL_SECURITY_INFORMATION: u32 = 0x0000_0004;
        const PROTECTED_DACL_SECURITY_INFORMATION: u32 = 0x8000_0000;

        #[link(name = "advapi32")]
        unsafe extern "system" {
            fn ConvertStringSecurityDescriptorToSecurityDescriptorW(
                string_security_descriptor: *const u16,
                revision: u32,
                security_descriptor: *mut *mut c_void,
                size: *mut u32,
            ) -> i32;
            fn GetSecurityDescriptorDacl(
                security_descriptor: *mut c_void,
                dacl_present: *mut i32,
                dacl: *mut *mut c_void,
                dacl_defaulted: *mut i32,
            ) -> i32;
            fn SetSecurityInfo(
                handle: HANDLE,
                object_type: u32,
                security_info: u32,
                owner: *mut c_void,
                group: *mut c_void,
                dacl: *mut c_void,
                sacl: *mut c_void,
            ) -> u32;
        }

        let sddl = sddl.encode_utf16().chain(Some(0)).collect::<Vec<_>>();
        let mut raw_descriptor = std::ptr::null_mut();
        if unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut raw_descriptor,
                std::ptr::null_mut(),
            )
        } == 0
        {
            return Err(std::io::Error::last_os_error());
        }
        let descriptor = WindowsSecurityDescriptor(raw_descriptor);
        let mut dacl_present = 0i32;
        let mut dacl = std::ptr::null_mut();
        let mut dacl_defaulted = 0i32;
        if unsafe {
            GetSecurityDescriptorDacl(
                descriptor.0,
                &mut dacl_present,
                &mut dacl,
                &mut dacl_defaulted,
            )
        } == 0
        {
            return Err(std::io::Error::last_os_error());
        }
        let status = unsafe {
            SetSecurityInfo(
                HANDLE(file.as_raw_handle()),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                dacl,
                std::ptr::null_mut(),
            )
        };
        if status != 0 {
            return Err(std::io::Error::from_raw_os_error(status as i32));
        }
        Ok(())
    }

    #[cfg(windows)]
    fn test_dacl_bytes(dacl: *mut std::ffi::c_void) -> Option<Vec<u8>> {
        if dacl.is_null() {
            return None;
        }
        let size =
            unsafe { std::ptr::read_unaligned((dacl.cast::<u8>()).add(2).cast::<u16>()) } as usize;
        assert!(
            size >= 8,
            "Windows ACL header must fit in its declared size"
        );
        Some(unsafe { std::slice::from_raw_parts(dacl.cast::<u8>(), size) }.to_vec())
    }

    #[cfg(windows)]
    #[test]
    fn scoped_write_replacement_preserves_target_specific_dacl() {
        use std::{fs::OpenOptions, os::windows::fs::OpenOptionsExt};

        let f = Fixture::new(false);
        let target_path = f.root.join("allowed.txt");
        fs::write(&target_path, "before").unwrap();
        let mut options = OpenOptions::new();
        let target_handle = options
            .access_mode(0x0006_0003) // FILE_READ_DATA | FILE_WRITE_DATA | READ_CONTROL | WRITE_DAC
            .share_mode(0x7) // share read/write/delete while exercising replacement
            .open(&target_path);
        let target_handle = match target_handle {
            Ok(file) => file,
            Err(error) if error.raw_os_error() == Some(5) => {
                eprintln!("Windows target-DACL regression skipped: this process lacks the ACL access needed to set the test DACL");
                return;
            }
            Err(error) => panic!("Could not open target with ACL access: {error}"),
        };
        if let Err(error) = set_test_file_dacl(&target_handle, "D:P(A;;FA;;;OW)") {
            if error.raw_os_error() == Some(5) {
                eprintln!("Windows target-DACL regression skipped: this process lacks the ACL access needed to set the test DACL");
                return;
            }
            panic!("Could not set target-specific DACL: {error}");
        }
        let expected_security = windows_file_dacl(&target_handle).unwrap();
        assert!(
            expected_security.protected,
            "test ACL must not inherit the parent DACL"
        );
        let expected_dacl = test_dacl_bytes(expected_security.dacl);
        drop(expected_security);
        drop(target_handle);

        write_scoped_text_file(&f.root, "allowed.txt", "after").unwrap();

        let replacement = File::open(&target_path).unwrap();
        let actual_security = windows_file_dacl(&replacement).unwrap();
        assert_eq!(test_dacl_bytes(actual_security.dacl), expected_dacl);
        assert!(
            actual_security.protected,
            "replacement must preserve the target DACL protection flag"
        );
        assert_eq!(fs::read_to_string(target_path).unwrap(), "after");
    }

    #[cfg(unix)]
    #[test]
    fn scoped_write_rejects_target_parent_moved_outside_after_resolution() {
        let f = Fixture::new(false);
        let parent = f.root.join("src");
        let moved_parent = f.base.join("moved-src");
        let outside = f.base.join("outside");
        fs::create_dir_all(&parent).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(parent.join("allowed.txt"), "before").unwrap();
        fs::write(outside.join("allowed.txt"), "outside before").unwrap();

        let target = resolve_scoped_write_target(&f.root, "src/allowed.txt").unwrap();
        fs::rename(&parent, &moved_parent).unwrap();
        std::os::unix::fs::symlink(&outside, &parent).unwrap();
        assert!(write_scoped_text_at(target, "authorized").is_err());

        assert_eq!(fs::read_to_string(moved_parent.join("allowed.txt")).unwrap(), "before");
        assert_eq!(fs::read_to_string(outside.join("allowed.txt")).unwrap(), "outside before");
    }

    #[cfg(unix)]
    #[test]
    fn scoped_write_rejects_project_root_moved_outside_after_resolution() {
        let f = Fixture::new(false);
        fs::create_dir_all(f.root.join("src")).unwrap();
        fs::write(f.root.join("src/allowed.txt"), "before").unwrap();
        let moved_root = f.base.join("moved-project");

        let target = resolve_scoped_write_target(&f.root, "src/allowed.txt").unwrap();
        fs::rename(&f.root, &moved_root).unwrap();
        assert!(write_scoped_text_at(target, "authorized").is_err());

        assert_eq!(fs::read_to_string(moved_root.join("src/allowed.txt")).unwrap(), "before");
    }

    #[cfg(unix)]
    #[test]
    fn scoped_write_entry_point_is_disabled_on_unix() {
        let f = Fixture::new(false);
        fs::write(f.root.join("allowed.txt"), "before").unwrap();

        let error = write_scoped_text_file(&f.root, "allowed.txt", "must not land").unwrap_err();

        assert!(error.contains("disabled on Unix"), "{error}");
        assert_eq!(fs::read_to_string(f.root.join("allowed.txt")).unwrap(), "before");
    }

    #[cfg(windows)]
    #[test]
    fn scoped_write_replacement_does_not_modify_a_hard_link_alias() {
        let f = Fixture::new(false);
        let outside = f.base.join("outside.txt");
        let allowed = f.root.join("allowed.txt");
        fs::write(&outside, "external before").unwrap();
        fs::hard_link(&outside, &allowed).unwrap();

        write_scoped_text_file(&f.root, "allowed.txt", "authorized").unwrap();

        assert_eq!(fs::read_to_string(&allowed).unwrap(), "authorized");
        assert_eq!(fs::read_to_string(&outside).unwrap(), "external before");
    }

    #[cfg(windows)]
    fn create_test_symlink(target: &Path, link: &Path, directory: bool) -> std::io::Result<()> {
        use std::os::windows::ffi::OsStrExt;

        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn CreateSymbolicLinkW(link_name: *const u16, target_name: *const u16, flags: u32) -> u8;
        }

        let link_name = link.as_os_str().encode_wide().chain(Some(0)).collect::<Vec<_>>();
        let target_name = target.as_os_str().encode_wide().chain(Some(0)).collect::<Vec<_>>();
        let flags = (if directory { 0x1 } else { 0 }) | 0x2; // ALLOW_UNPRIVILEGED_CREATE
        if unsafe { CreateSymbolicLinkW(link_name.as_ptr(), target_name.as_ptr(), flags) } == 0 {
            Err(std::io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    #[cfg(windows)]
    #[test]
    fn scoped_write_rejects_file_and_ancestor_symlinks() {
        let f = Fixture::new(false);
        let outside_dir = f.base.join("outside-dir");
        fs::create_dir_all(&outside_dir).unwrap();
        fs::write(outside_dir.join("allowed.txt"), "outside before").unwrap();
        fs::write(f.base.join("outside.txt"), "outside file before").unwrap();

        if let Err(error) = create_test_symlink(&outside_dir, &f.root.join("src"), true) {
            if error.raw_os_error() == Some(1314) {
                eprintln!("Windows symlink assertions not run: this process lacks symlink-creation privilege");
                return;
            }
            panic!("Could not create test ancestor symlink: {error}");
        }
        assert!(validate_scoped_write_path(&f.root, "src/allowed.txt").is_err());
        assert!(write_scoped_text_file(&f.root, "src/allowed.txt", "must not land").is_err());

        if let Err(error) = create_test_symlink(&f.base.join("outside.txt"), &f.root.join("allowed.txt"), false) {
            if error.raw_os_error() == Some(1314) {
                eprintln!("Windows symlink assertions not run: this process lacks symlink-creation privilege");
                return;
            }
            panic!("Could not create test leaf symlink: {error}");
        }
        assert!(validate_scoped_write_path(&f.root, "allowed.txt").is_err());
        assert!(write_scoped_text_file(&f.root, "allowed.txt", "must not land").is_err());

        assert_eq!(fs::read_to_string(outside_dir.join("allowed.txt")).unwrap(), "outside before");
        assert_eq!(fs::read_to_string(f.base.join("outside.txt")).unwrap(), "outside file before");
    }

    #[cfg(unix)]
    #[test]
    fn scoped_write_validation_rejects_final_and_ancestor_symlinks() {
        use std::os::unix::fs::symlink;

        let f = Fixture::new(false);
        let outside_dir = f.base.join("outside-dir");
        fs::create_dir_all(&outside_dir).unwrap();
        fs::write(outside_dir.join("allowed.txt"), "outside before").unwrap();
        fs::write(f.base.join("outside.txt"), "outside file before").unwrap();

        symlink(&outside_dir, f.root.join("src")).unwrap();
        assert!(validate_scoped_write_path(&f.root, "src/allowed.txt").is_err());

        symlink(f.base.join("outside.txt"), f.root.join("allowed.txt")).unwrap();
        assert!(validate_scoped_write_path(&f.root, "allowed.txt").is_err());
        assert_eq!(fs::read_to_string(outside_dir.join("allowed.txt")).unwrap(), "outside before");
        assert_eq!(fs::read_to_string(f.base.join("outside.txt")).unwrap(), "outside file before");
    }

    #[cfg(windows)]
    #[test]
    fn scoped_write_parent_cannot_be_swapped_while_handles_are_open() {
        let f = Fixture::new(false);
        let parent = f.root.join("src");
        let moved_parent = f.base.join("moved-src");
        fs::create_dir_all(&parent).unwrap();
        fs::write(parent.join("allowed.txt"), "before").unwrap();
        fs::write(f.base.join("outside.txt"), "outside before").unwrap();

        let target = resolve_scoped_write_target(&f.root, "src/allowed.txt").unwrap();
        assert!(fs::rename(&parent, &moved_parent).is_err(), "an open scoped parent must not be renamed");
        write_scoped_text_at(target, "authorized").unwrap();

        assert_eq!(fs::read_to_string(parent.join("allowed.txt")).unwrap(), "authorized");
        assert_eq!(fs::read_to_string(f.base.join("outside.txt")).unwrap(), "outside before");
    }

    #[test]
    fn question_images_are_scoped_typed_and_encoded() {
        let f = Fixture::new(false);
        fs::write(f.root.join("chart.png"), [137, 80, 78, 71]).unwrap();
        fs::write(f.root.join("notes.txt"), "hello").unwrap();
        fs::write(f.base.join("outside.png"), [137, 80, 78, 71]).unwrap();
        assert_eq!(image_data_url(&f.root, "chart.png").unwrap(), "data:image/png;base64,iVBORw==");
        assert!(image_data_url(&f.root, "notes.txt").is_err(), "not an image");
        assert!(image_data_url(&f.root, "../outside.png").is_err(), "outside the project");
        assert!(image_data_url(&f.root, "missing.png").is_err());
    }

    /// Round 11: a FIFO (or device) named like an image is refused before it is opened,
    /// which would otherwise block the phone's request until a writer appeared.
    #[cfg(unix)]
    #[test]
    fn fifos_named_like_images_or_documents_are_never_opened() {
        let f = Fixture::new(false);
        for name in ["x.png", "x.pdf"] {
            let status = Command::new("mkfifo").arg(f.root.join(name)).status().unwrap();
            assert!(status.success());
        }
        let (done, finished) = std::sync::mpsc::channel();
        let root = f.root.clone();
        std::thread::spawn(move || {
            let image = image_data_url(&root, "x.png");
            let document = read_document_bytes(&root, "x.pdf");
            let text = read_file(&root, "x.png".into());
            let _ = done.send((image, document, text));
        });
        let (image, document, text) = finished.recv_timeout(std::time::Duration::from_secs(5)).expect("a FIFO blocked the read");
        assert!(image.is_err());
        assert!(document.is_err());
        assert!(text.is_err());
    }

    #[test]
    fn document_bytes_are_scoped_typed_and_larger_than_text_previews() {
        let f = Fixture::new(false);
        let large = vec![7u8; FILE_LIMIT * 4];
        fs::write(f.root.join("Report.PDF"), &large).unwrap();
        fs::write(f.root.join("notes.txt"), "hello").unwrap();
        fs::write(f.base.join("outside.docx"), b"PK").unwrap();
        assert_eq!(read_document_bytes(&f.root, "Report.PDF").unwrap(), large, "beyond the 128 KiB text limit");
        assert!(read_document_bytes(&f.root, "notes.txt").is_err(), "not a document");
        assert!(read_document_bytes(&f.root, "../outside.docx").is_err(), "outside the project");
        assert!(read_document_bytes(&f.root, "missing.xlsx").is_err());
        #[cfg(unix)]
        {
            fs::create_dir_all(f.root.join(".git")).unwrap();
            fs::write(f.root.join(".git/config"), "[core]").unwrap();
            std::os::unix::fs::symlink(f.root.join(".git/config"), f.root.join("disguised.pdf")).unwrap();
            std::os::unix::fs::symlink(f.root.join("notes.txt"), f.root.join("notes.pdf")).unwrap();
            assert!(read_document_bytes(&f.root, "disguised.pdf").is_err(), "a link into .git");
            assert!(read_document_bytes(&f.root, "notes.pdf").is_err(), "a link to a non-document");
        }
    }

    #[test]
    fn file_reads_are_scoped_and_bounded() {
        let f = Fixture::new(false);
        fs::write(f.root.join("notes.txt"), "hello").unwrap();
        fs::write(f.base.join("outside.txt"), "private").unwrap();
        assert_eq!(read_file(&f.root, "notes.txt".into()).unwrap(), "hello");
        assert!(read_file(&f.root, "../outside.txt".into()).is_err());
        assert!(read_file(&f.root, f.base.join("outside.txt").display().to_string()).is_err());
        fs::write(f.root.join("large.txt"), vec![b'x'; 128 * 1024 + 1]).unwrap();
        assert!(read_file(&f.root, "large.txt".into()).is_err());
        fs::write(f.root.join("binary.bin"), [0, 1, 2]).unwrap();
        assert!(read_file(&f.root, "binary.bin".into()).is_err());
        assert!(read_file(&f.root, ".".into()).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_cannot_escape_project() {
        let f = Fixture::new(true);
        fs::write(f.base.join("secret"), "private").unwrap();
        std::os::unix::fs::symlink(&f.base, f.root.join("escape")).unwrap();
        assert!(read_file(&f.root, "escape/secret".into()).is_err());
        assert!(list_files(&f.root, Some("escape".into())).is_err());
        assert!(git_stage(&f.root, vec!["escape/secret".into()], true).is_err());
        assert!(git_diff(&f.root, Some("escape/secret".into()), false).is_err());
        fs::write(f.root.join("local"), "safe").unwrap();
        std::os::unix::fs::symlink("local", f.root.join("local-link")).unwrap();
        assert_eq!(read_file(&f.root, "local-link".into()).unwrap(), "safe");
    }

    #[cfg(unix)]
    #[test]
    fn listing_preserves_backslash_and_newline_filenames() {
        let f = Fixture::new(false);
        fs::write(f.root.join("back\\slash\nfile.txt"), "literal").unwrap();
        let files = list_files(&f.root, None).unwrap();
        assert_eq!(files[0].path, "back\\slash\nfile.txt");
        assert_eq!(
            read_file(&f.root, files[0].path.clone()).unwrap(),
            "literal"
        );
    }

    #[test]
    fn unstage_supports_an_unborn_branch() {
        let f = Fixture::new(false);
        f.git(&["init", "-b", "main"]);
        fs::write(f.root.join("first.txt"), "first").unwrap();
        git_stage(&f.root, vec!["first.txt".into()], true).unwrap();
        assert_eq!(git_status(&f.root).unwrap().files[0].index, "A");
        git_stage(&f.root, vec!["first.txt".into()], false).unwrap();
        assert_eq!(git_status(&f.root).unwrap().files[0].index, "?");
        assert!(f.root.join("first.txt").is_file());
    }

    #[cfg(unix)]
    #[test]
    fn explicit_commit_preserves_repository_hooks() {
        use std::os::unix::fs::PermissionsExt;
        let f = Fixture::new(true);
        // Use the fixture's hooks even when the user configures a different hooksPath.
        f.git(&["config", "core.hooksPath", ".git/hooks"]);
        let hook = f.root.join(".git/hooks/pre-commit");
        fs::write(&hook, "#!/bin/sh\necho Test hook refused >&2\nexit 1\n").unwrap();
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(f.root.join("file"), "data").unwrap();
        git_stage(&f.root, vec!["file".into()], true).unwrap();
        assert!(git_commit(&f.root, "Should fail".into())
            .unwrap_err()
            .contains("Test hook refused"));
    }

    #[test]
    fn folder_listing_is_one_level_and_bounded() {
        let f = Fixture::new(true);
        fs::create_dir(f.root.join("src")).unwrap();
        fs::write(f.root.join("src/main.rs"), "main").unwrap();
        let files = list_files(&f.root, None).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path, "src");
        assert!(files[0].is_dir);
        assert_eq!(
            list_files(&f.root, Some("src".into())).unwrap()[0].path,
            "src/main.rs"
        );
        for i in 0..510 {
            fs::write(f.root.join(format!("f{i}")), "").unwrap();
        }
        assert_eq!(list_files(&f.root, None).unwrap().len(), 500);
    }

    #[test]
    fn plain_entries_are_listed_without_spending_a_path_check() {
        let f = Fixture::new(false);
        fs::create_dir(f.root.join("src")).unwrap();
        for i in 0..50 {
            fs::write(f.root.join(format!("f{i}")), "").unwrap();
        }
        // No link checks at all: a plain entry must not need one, however many there are.
        let files = list_directory(&f.root, None, LIST_ENTRIES, 0).unwrap();
        assert_eq!(files.len(), 51);
        assert_eq!((files[0].path.as_str(), files[0].is_dir), ("src", true));
        assert!(files[1..].iter().all(|file| !file.is_dir));
    }

    #[test]
    fn listing_stops_at_its_entry_budget() {
        let f = Fixture::new(false);
        for i in 0..50 {
            fs::write(f.root.join(format!("f{i}")), "").unwrap();
        }
        assert_eq!(list_directory(&f.root, None, 7, 0).unwrap().len(), 7);
    }

    #[cfg(unix)]
    #[test]
    fn listing_resolves_only_a_bounded_number_of_links() {
        let f = Fixture::new(false);
        fs::write(f.root.join("target"), "").unwrap();
        for i in 0..10 {
            std::os::unix::fs::symlink("target", f.root.join(format!("link{i}"))).unwrap();
        }
        let listed = |checks| list_directory(&f.root, None, LIST_ENTRIES, checks).unwrap().len();
        assert_eq!(listed(3), 4, "the file and the first three links");
        assert_eq!(listed(10), 11);
    }

    #[cfg(unix)]
    #[test]
    fn process_deadline_also_bounds_inherited_output_pipes() {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", "sleep 2 &"]);
        let started = Instant::now();
        let result = run_process(command, "Fixture", 1024, Duration::from_millis(100));
        assert!(result.is_err());
        assert!(started.elapsed() < Duration::from_millis(750), "pipe draining must share the process deadline");
    }

    #[test]
    fn status_diff_stage_commit_and_unstage_handle_literal_names() {
        let f = Fixture::new(true);
        let name = "name with spaces.txt";
        fs::write(f.root.join(name), "first\n").unwrap();
        fs::write(f.root.join("other.txt"), "other\n").unwrap();
        let status = git_status(&f.root).unwrap();
        assert!(status.is_repo);
        assert_eq!(status.branch, "main");
        assert!(status
            .files
            .iter()
            .any(|v| v.path == name && v.index == "?"));
        assert!(git_diff(&f.root, Some(name.into()), false)
            .unwrap()
            .contains("+first"));
        assert!(git_diff(&f.root, None, false).unwrap().contains("+first"));
        git_stage(&f.root, vec![name.into()], true).unwrap();
        assert!(git_diff(&f.root, Some(name.into()), true)
            .unwrap()
            .contains("+first"));
        git_stage(&f.root, vec![name.into()], false).unwrap();
        assert!(!git_status(&f.root)
            .unwrap()
            .files
            .iter()
            .any(|v| v.index == "A"));
        git_stage(&f.root, vec![name.into()], true).unwrap();
        assert!(!git_commit(&f.root, "Add literal filename".into())
            .unwrap()
            .is_empty());
        fs::remove_file(f.root.join(name)).unwrap();
        assert!(git_diff(&f.root, Some(name.into()), false)
            .unwrap()
            .contains("-first"));
        git_stage(&f.root, vec![name.into()], true).unwrap();
        assert!(git_status(&f.root)
            .unwrap()
            .files
            .iter()
            .any(|v| v.path == name && v.index == "D"));
        // Brackets are valid Windows filename characters and still exercise
        // literal Git pathspec handling: this must not stage other.txt.
        fs::write(f.root.join("[o]ther.txt"), "literal pattern\n").unwrap();
        git_stage(&f.root, vec!["[o]ther.txt".into()], true).unwrap();
        #[cfg(unix)]
        {
            fs::write(f.root.join("*.txt"), "literal wildcard\n").unwrap();
            git_stage(&f.root, vec!["*.txt".into()], true).unwrap();
        }
        assert!(git_status(&f.root)
            .unwrap()
            .files
            .iter()
            .any(|v| v.path == "other.txt" && v.index == "?"));
    }

    #[test]
    fn porcelain_renames_do_not_swallow_next_entry() {
        let f = Fixture::new(true);
        fs::write(f.root.join("old name.txt"), "same\n").unwrap();
        f.git(&["add", "."]);
        f.git(&[
            "-c",
            "core.hooksPath=/dev/null",
            "commit",
            "-m",
            "Add original",
        ]);
        f.git(&["mv", "old name.txt", "new name.txt"]);
        fs::write(f.root.join("tail.txt"), "tail").unwrap();
        let files = git_status(&f.root).unwrap().files;
        assert_eq!(files.len(), 2);
        assert!(files
            .iter()
            .any(|v| v.path == "new name.txt" && v.index == "R"));
        assert!(files.iter().any(|v| v.path == "tail.txt" && v.index == "?"));
    }

    #[test]
    fn path_diffs_cover_tracked_untracked_staged_and_clean_files() {
        let f = Fixture::new(true);
        fs::create_dir(f.root.join("dir")).unwrap();
        fs::write(f.root.join("tracked.txt"), "old\n").unwrap();
        fs::write(f.root.join("clean.txt"), "same\n").unwrap();
        fs::write(f.root.join(".gitignore"), "ignored.txt\n").unwrap();
        f.git(&["add", "."]);
        f.git(&["-c", "core.hooksPath=/dev/null", "commit", "-m", "Base"]);
        fs::write(f.root.join("tracked.txt"), "new\n").unwrap();
        fs::write(f.root.join("dir/fresh.txt"), "fresh\n").unwrap();
        fs::write(f.root.join("ignored.txt"), "hidden\n").unwrap();
        fs::write(f.root.join("staged.txt"), "staged\n").unwrap();
        f.git(&["add", "staged.txt"]);
        let diff = |path: &str, staged| git_diff(&f.root, Some(path.into()), staged).unwrap();

        let tracked = diff("tracked.txt", false);
        assert!(tracked.contains("-old") && tracked.contains("+new") && !tracked.contains("fresh"));
        let untracked = diff("dir/fresh.txt", false);
        assert!(untracked.contains("new file mode") && untracked.contains("+fresh"));
        assert!(diff("staged.txt", true).contains("+staged"));
        assert!(diff("staged.txt", false).is_empty(), "staged-only file has no worktree diff");
        assert!(diff("dir/fresh.txt", true).is_empty(), "untracked files are never staged");
        assert!(diff("clean.txt", false).is_empty());
        assert!(diff("ignored.txt", false).is_empty());
        assert!(diff("missing.txt", false).is_empty());
        assert!(diff("dir", false).is_empty(), "untracked previews match exact paths only");

        let all = git_diff(&f.root, None, false).unwrap();
        assert!(all.contains("+new") && all.contains("+fresh"));
        assert!(!all.contains("+staged") && !all.contains("hidden"));
    }

    #[test]
    fn repository_cache_is_dropped_when_the_repository_goes_away() {
        let f = Fixture::new(true);
        fs::write(f.root.join("a.txt"), "a\n").unwrap();
        let cached = || verified_repositories().lock().unwrap().contains_key(&f.root);
        assert!(!cached());
        assert!(git_status(&f.root).unwrap().is_repo);
        assert!(cached(), "a status refresh seeds the check git_diff reuses");
        assert!(git_diff(&f.root, Some("a.txt".into()), false).unwrap().contains("+a"));
        assert!(cached());
        // A corrupt HEAD passes the cheap check, so the failing diff itself must evict.
        fs::write(f.root.join(".git/HEAD"), "garbage\n").unwrap();
        assert!(git_diff(&f.root, Some("a.txt".into()), false).is_err());
        assert!(!cached());
        fs::write(f.root.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        assert!(git_diff(&f.root, None, false).unwrap().contains("+a"));
        assert!(cached());
        // A removed repository fails the cheap check and is verified again.
        fs::remove_dir_all(f.root.join(".git")).unwrap();
        assert!(git_diff(&f.root, Some("a.txt".into()), false).is_err());
        assert!(!cached());
        assert!(!git_status(&f.root).unwrap().is_repo);
        assert!(!cached());
    }

    #[test]
    fn diff_is_bounded_and_external_diff_is_disabled() {
        let f = Fixture::new(true);
        fs::write(f.root.join("large.txt"), "line\n".repeat(100_000)).unwrap();
        f.git(&["add", "."]);
        f.git(&[
            "-c",
            "core.hooksPath=/dev/null",
            "commit",
            "-m",
            "Add large",
        ]);
        fs::write(f.root.join("large.txt"), "changed\n".repeat(100_000)).unwrap();
        f.git(&["config", "diff.external", "false"]);
        let diff = git_diff(&f.root, Some("large.txt".into()), false).unwrap();
        assert!(diff.len() <= 256 * 1024);
        assert!(diff.contains("Preview truncated"));
    }

    #[test]
    fn non_repository_has_clear_status_and_commit_rejects_empty_message() {
        let f = Fixture::new(false);
        assert!(!git_status(&f.root).unwrap().is_repo);
        assert!(git_commit(&f.root, " ".into()).is_err());
    }

    #[test]
    fn repository_discovery_reports_git_errors() {
        let f = Fixture::new(true);
        fs::write(f.root.join(".git/config"), "[invalid section\n").unwrap();
        let error = git_status(&f.root).unwrap_err();
        assert!(error.contains("bad config"), "{error}");
    }

    #[cfg(unix)]
    #[test]
    fn listing_skips_outside_symlinks_but_reports_access_errors() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let f = Fixture::new(false);
        fs::write(f.root.join("safe"), "visible").unwrap();
        symlink(&f.base, f.root.join("outside")).unwrap();
        let files = list_files(&f.root, None).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].name, "safe");

        let locked = f.root.join("locked");
        fs::create_dir(&locked).unwrap();
        fs::write(locked.join("secret"), "unreadable").unwrap();
        symlink("locked/secret", f.root.join("inaccessible")).unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        let result = list_files(&f.root, None);
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
        // Root can bypass these mode bits; normal desktop users cannot.
        if unsafe { libc::geteuid() } != 0 {
            let error = result.unwrap_err();
            assert!(error.contains("inaccessible"), "{error}");
            assert!(error.contains("Permission denied"), "{error}");
        }
    }

    #[test]
    fn worktree_is_a_sibling_and_does_not_overwrite_existing_paths() {
        let f = Fixture::new(true);
        let path = create_worktree(&f.root, "feature-one".into()).unwrap();
        assert!(path.starts_with(f.base.join("project-worktrees")));
        assert!(!path.starts_with(&f.root));
        assert_eq!(git_status(&path).unwrap().branch, "pandacode/feature-one");
        assert!(create_worktree(&f.root, "feature-one".into()).is_err());
        assert!(create_worktree(&f.root, "../../escape".into()).is_err());
    }

    #[test]
    fn merging_a_worktree_lands_committed_work_on_main_and_refuses_unsafe_states() {
        let f = Fixture::new(true);
        let path = create_worktree(&f.root, "fast".into()).unwrap();
        let in_worktree = |args: &[&str]| assert!(Command::new("git").arg("-C").arg(git_path(&path)).args(args).output().unwrap().status.success());
        // Uncommitted work in the worktree is never merged.
        fs::write(path.join("speed.txt"), "faster").unwrap();
        assert!(merge_worktree(&f.root, &path).unwrap_err().contains("uncommitted"));
        in_worktree(&["add", "speed.txt"]);
        in_worktree(&["-c", "core.hooksPath=/dev/null", "commit", "-m", "Faster"]);
        // The project checkout moves to main for the merge and gains the commit.
        f.git(&["switch", "-c", "elsewhere"]);
        let merged = merge_worktree(&f.root, &path).unwrap();
        assert_eq!((merged.branch.as_str(), merged.target.as_str(), merged.commits), ("pandacode/fast", "main", 1));
        assert_eq!(merged.switched_from.as_deref(), Some("elsewhere"));
        assert_eq!(fs::read_to_string(f.root.join("speed.txt")).unwrap(), "faster");
        assert!(worktree_status(&f.root, &path, None).unwrap().merged);
        // Merging again has nothing left to bring over.
        assert_eq!(merge_worktree(&f.root, &path).unwrap().commits, 0);

        // A conflict aborts cleanly: main keeps its own version and no merge is left open.
        fs::write(f.root.join("speed.txt"), "main's take").unwrap();
        f.git(&["-c", "core.hooksPath=/dev/null", "commit", "-am", "Main"]);
        fs::write(path.join("speed.txt"), "worktree's take").unwrap();
        in_worktree(&["-c", "core.hooksPath=/dev/null", "commit", "-am", "Worktree"]);
        let error = merge_worktree(&f.root, &path).unwrap_err();
        assert!(error.contains("conflicts in speed.txt"), "{error}");
        assert_eq!(fs::read_to_string(f.root.join("speed.txt")).unwrap(), "main's take");
        assert!(!f.root.join(".git/MERGE_HEAD").exists());

        // Uncommitted tracked changes in the project checkout block the merge.
        fs::write(f.root.join("speed.txt"), "edited").unwrap();
        assert!(merge_worktree(&f.root, &path).unwrap_err().contains("project checkout has uncommitted"));
    }

    #[test]
    fn switching_branches_accepts_only_local_branches_and_keeps_uncommitted_work_safe() {
        let f = Fixture::new(true);
        f.git(&["branch", "feature"]);
        assert_eq!(git_switch(&f.root, "feature").unwrap().current, "feature");
        assert_eq!(git_switch(&f.root, "main").unwrap().current, "main");
        assert!(git_switch(&f.root, "--orphan").unwrap_err().contains("no local branch"));
        assert!(git_switch(&f.root, "missing").unwrap_err().contains("no local branch"));

        // A change that the other branch would overwrite stops the switch; nothing is lost.
        fs::write(f.root.join("note.txt"), "on main").unwrap();
        f.git(&["add", "note.txt"]);
        f.git(&["-c", "core.hooksPath=/dev/null", "commit", "-m", "Note"]);
        f.git(&["switch", "feature"]);
        fs::write(f.root.join("note.txt"), "draft").unwrap();
        assert!(git_switch(&f.root, "main").is_err());
        assert_eq!(git_branches(&f.root).unwrap().current, "feature");
        assert_eq!(fs::read_to_string(f.root.join("note.txt")).unwrap(), "draft");
    }

    #[test]
    fn worktree_status_rejects_truncated_git_output_as_clean() {
        let f = Fixture::new(true);
        fs::write(f.root.join("dirty.txt"), "unsaved").unwrap();
        let args = ["status", "--porcelain=v1", "-z", "--untracked-files=all"];
        let full = checked(run_git(&f.root, &args, STATUS_LIMIT, false).unwrap()).unwrap();
        assert_eq!(worktree_change_summary(&full), (1, false));
        let truncated = checked(run_git(&f.root, &args, 1, false).unwrap()).unwrap();
        assert!(truncated.truncated);
        assert!(!worktree_change_summary(&truncated).1);
        let empty = checked(run_git(&f.root, &args, 0, false).unwrap()).unwrap();
        assert!(empty.truncated);
        assert_eq!(worktree_change_summary(&empty), (0, false));
        fs::remove_file(f.root.join("dirty.txt")).unwrap();
        let clean = checked(run_git(&f.root, &args, STATUS_LIMIT, false).unwrap()).unwrap();
        assert_eq!(worktree_change_summary(&clean), (0, true));
    }

    #[test]
    fn worktree_lifecycle_reports_state_and_removes_only_clean_checkouts() {
        let f = Fixture::new(true);
        fs::write(f.root.join("base.txt"), "base").unwrap();
        git_stage(&f.root, vec!["base.txt".into()], true).unwrap();
        git_commit(&f.root, "Base commit".into()).unwrap();
        let branches = git_branches(&f.root).unwrap();
        assert!(!branches.current.is_empty());
        assert!(branches.branches.contains(&branches.current));
        assert_eq!(branches.default_branch, "main");

        // A start point is honored, an existing branch can be reused, and a duplicate is explained.
        let created = create_worktree_with(&f.root, "lifecycle", Some(&branches.current), false).unwrap();
        assert_eq!(created.branch, "pandacode/lifecycle");
        let duplicate = create_worktree_with(&f.root, "lifecycle", None, false).unwrap_err();
        assert!(duplicate.contains("already exists"), "{duplicate}");
        assert!(create_worktree_with(&f.root, "lifecycle", None, true).is_err(), "branch is checked out");
        assert!(create_worktree_with(&f.root, "ghost", None, true).unwrap_err().contains("does not exist"));
        assert!(create_worktree_with(&f.root, "bad-base", Some("nope"), false).unwrap_err().contains("not found"));

        let status = worktree_status(&f.root, &created.path, Some(&created.branch)).unwrap();
        assert!(status.exists && status.clean && status.merged && !status.has_upstream);
        assert_eq!(status.branch, "pandacode/lifecycle");

        // Dirty checkouts are never removed; the status says why.
        fs::write(created.path.join("wip.txt"), "unsaved").unwrap();
        let dirty = worktree_status(&f.root, &created.path, None).unwrap();
        assert!(!dirty.clean && dirty.changes == 1);
        assert!(remove_worktree(&f.root, &created.path, None, true).is_err());
        assert!(created.path.is_dir());
        fs::remove_file(created.path.join("wip.txt")).unwrap();

        // An unmerged branch survives removal; a merged one is deleted.
        fs::write(created.path.join("feature.txt"), "feature").unwrap();
        git_stage(&created.path, vec!["feature.txt".into()], true).unwrap();
        git_commit(&created.path, "Feature commit".into()).unwrap();
        assert!(!worktree_status(&f.root, &created.path, None).unwrap().merged);
        let removal = remove_worktree(&f.root, &created.path, Some("pandacode/lifecycle"), true).unwrap();
        assert!(removal.removed && !removal.branch_deleted);
        assert!(removal.note.contains("kept"), "{}", removal.note);
        assert!(!created.path.exists());
        assert!(ref_exists(&f.root, "refs/heads/pandacode/lifecycle").unwrap());

        // The branch can come back at the same path, then go for good once merged.
        let restored = recreate_worktree(&f.root, &created.path, Some("pandacode/lifecycle")).unwrap();
        assert_eq!(restored, created.path);
        assert_eq!(git_status(&restored).unwrap().branch, "pandacode/lifecycle");
        checked(run_git(&f.root, &["merge", "--no-edit", "pandacode/lifecycle"], 16 * 1024, false).unwrap()).unwrap();
        assert!(worktree_status(&f.root, &restored, None).unwrap().merged);
        let removal = remove_worktree(&f.root, &restored, None, true).unwrap();
        assert!(removal.removed && removal.branch_deleted && removal.note.is_empty());
        assert!(!ref_exists(&f.root, "refs/heads/pandacode/lifecycle").unwrap());
        assert!(remove_worktree(&f.root, &f.root, None, false).is_err());
    }

    #[test]
    fn missing_worktree_folder_is_recognized_and_recreated_from_the_registry() {
        let f = Fixture::new(true);
        let created = create_worktree_with(&f.root, "vanished", None, false).unwrap();
        let registered = worktree_entry(&f.root, &created.path).unwrap().unwrap();
        assert_eq!(registered.branch.as_deref(), Some("pandacode/vanished"));
        assert!(!registered.prunable);
        fs::remove_dir_all(&created.path).unwrap();
        let registered = worktree_entry(&f.root, &created.path).unwrap().unwrap();
        assert_eq!(registered.branch.as_deref(), Some("pandacode/vanished"));
        assert!(registered.prunable);
        let unrelated = f.base.join("unrelated").join(created.path.file_name().unwrap());
        assert!(worktree_entry(&f.root, &unrelated).unwrap().is_none());
        let status = worktree_status(&f.root, &created.path, None).unwrap();
        assert!(!status.exists);
        assert_eq!(status.branch, "pandacode/vanished", "branch comes from git worktree list");
        let restored = recreate_worktree(&f.root, &created.path, None).unwrap();
        assert!(restored.join(".git").is_file());
        let removal = remove_worktree(&f.root, &restored, None, false).unwrap();
        assert!(removal.removed && !removal.branch_deleted);
        assert!(ref_exists(&f.root, "refs/heads/pandacode/vanished").unwrap());
    }

    #[test]
    fn worktree_preserves_explicit_current_and_legacy_prefixes() {
        let f = Fixture::new(true);
        // Historical branch and path prefixes remain supported after a rename.
        for prefix in ["pandacode", "kingcode", "codex"] {
            let branch = format!("{prefix}/existing-convention");
            let path = create_worktree(&f.root, branch.clone()).unwrap();
            assert_eq!(git_status(&path).unwrap().branch, branch);
            assert_eq!(
                path,
                f.base
                    .join(format!("project-worktrees/{prefix}-existing-convention"))
            );
            assert_eq!(
                legacy_worktree_parent(&path, std::slice::from_ref(&f.root)),
                Some(f.root.clone())
            );
        }
    }
    #[test]
    fn worktree_creates_an_isolated_task_in_the_same_project_and_survives_restart() {
        use crate::storage::Store;
        use std::sync::{Arc, Mutex};
        let fixture = Fixture::new(true);
        fs::write(fixture.root.join("checkout.txt"), "main checkout").unwrap();
        fixture.git(&["add", "checkout.txt"]);
        fixture.git(&[
            "-c",
            "core.hooksPath=/dev/null",
            "commit",
            "-m",
            "Track checkout",
        ]);
        let database = fixture.base.join("store.sqlite");
        let store = Arc::new(Mutex::new(Store::open(&database).unwrap()));
        let (project, source) = {
            let store = store.lock().unwrap();
            let project = store.add_project(&fixture.root).unwrap();
            let source = store
                .create_session(&project.id, "codex", "gpt-5.6-sol", "full")
                .unwrap();
            let source = store
                .set_reasoning_effort(&source.id, Some("high"))
                .unwrap();
            store
                .record_context_usage(
                    &source.id,
                    &crate::storage::ContextUsage {
                        used_tokens: 30_000,
                        context_window: Some(200_000),
                    },
                )
                .unwrap();
            store
                .message(&source.id, "user", "Existing conversation")
                .unwrap();
            store.resume(&source.id, "existing-remote-session").unwrap();
            (project, source)
        };
        let task = crate::create_worktree_task(&store, &source.id, "isolated-task".into()).unwrap();
        let path = PathBuf::from(task.worktree_path.as_ref().unwrap());
        assert_ne!(task.id, source.id);
        assert_eq!(task.project_id, project.id);
        assert_eq!(task.provider, source.provider);
        assert_eq!(task.model, source.model);
        assert_eq!(task.reasoning_effort.as_deref(), Some("high"));
        assert!(task.context_usage.is_none());
        assert_eq!(task.mode, "full");
        assert!(task.resume_id.is_none());
        fs::write(path.join("checkout.txt"), "worktree checkout").unwrap();
        {
            let store = store.lock().unwrap();
            assert_eq!(store.projects().unwrap().len(), 1);
            assert_eq!(store.sessions().unwrap().len(), 2);
            assert!(store.messages(&task.id, None).unwrap().is_empty());
            assert_eq!(
                store.session(&source.id).unwrap().resume_id.as_deref(),
                Some("existing-remote-session")
            );
            let worktree_root = store.workspace_root(&project.id, Some(&task.id)).unwrap();
            let main_root = store.workspace_root(&project.id, Some(&source.id)).unwrap();
            assert_eq!(
                read_file(&worktree_root, "checkout.txt".into()).unwrap(),
                "worktree checkout"
            );
            assert_eq!(
                read_file(&main_root, "checkout.txt".into()).unwrap(),
                "main checkout"
            );
            assert_eq!(
                store.workspace_root(&project.id, None).unwrap(),
                fixture.root
            );
            assert_eq!(
                git_status(&worktree_root).unwrap().branch,
                "pandacode/isolated-task"
            );
            assert_eq!(git_status(&main_root).unwrap().branch, "main");
            git_stage(&worktree_root, vec!["checkout.txt".into()], true).unwrap();
            assert_eq!(git_status(&worktree_root).unwrap().files[0].index, "M");
            assert!(git_status(&main_root).unwrap().files.is_empty());
            git_commit(&worktree_root, "Change worktree checkout".into()).unwrap();
        }
        let nested = crate::create_worktree_task(&store, &task.id, "nested-task".into()).unwrap();
        assert_eq!(nested.project_id, project.id);
        assert_eq!(nested.reasoning_effort.as_deref(), Some("high"));
        assert!(nested.context_usage.is_none());
        assert_eq!(
            read_file(
                Path::new(nested.worktree_path.as_ref().unwrap()),
                "checkout.txt".into()
            )
            .unwrap(),
            "worktree checkout"
        );
        assert_eq!(store.lock().unwrap().projects().unwrap().len(), 1);
        drop(store);
        let reopened = Store::open(&database).unwrap();
        assert_eq!(
            reopened
                .session(&task.id)
                .unwrap()
                .reasoning_effort
                .as_deref(),
            Some("high")
        );
        assert!(reopened.session(&task.id).unwrap().context_usage.is_none());
        assert_eq!(
            reopened.session(&task.id).unwrap().worktree_path,
            task.worktree_path
        );
        assert_eq!(
            reopened
                .workspace_root(&project.id, Some(&nested.id))
                .unwrap(),
            PathBuf::from(nested.worktree_path.unwrap())
        );
    }

    #[test]
    fn worktree_task_rejects_project_reassignment_mismatched_context_and_missing_checkout() {
        use crate::storage::Store;
        use std::sync::{Arc, Mutex};
        let fixture = Fixture::new(true);
        let store = Arc::new(Mutex::new(Store::open(Path::new(":memory:")).unwrap()));
        let source = {
            let store = store.lock().unwrap();
            let project = store.add_project(&fixture.root).unwrap();
            store
                .create_session(&project.id, "claude", "sonnet", "ask")
                .unwrap()
        };
        let task = crate::create_worktree_task(&store, &source.id, "guarded-task".into()).unwrap();
        {
            let store = store.lock().unwrap();
            let other = store.add_project(&fixture.base).unwrap();
            assert!(store
                .workspace_root(&other.id, Some(&task.id))
                .unwrap_err()
                .contains("does not belong"));
            assert!(store
                .configure(&task.id, "kimi", "other-model", Some(&other.id))
                .unwrap_err()
                .contains("original project"));
            let unchanged = store.session(&task.id).unwrap();
            assert_eq!(unchanged.provider, "claude");
            assert_eq!(unchanged.model, "sonnet");
            assert_eq!(unchanged.project_id, source.project_id);
            let changed = store
                .configure(&task.id, "kimi", "kimi-code", Some(&source.project_id))
                .unwrap();
            assert_eq!(changed.provider, "kimi");
            assert_eq!(changed.worktree_path, task.worktree_path);
            let metadata_path = Path::new(task.worktree_path.as_ref().unwrap()).join(".git");
            let metadata = fs::read(&metadata_path).unwrap();
            fs::remove_file(&metadata_path).unwrap();
            assert!(store
                .workspace_root(&source.project_id, Some(&task.id))
                .unwrap_err()
                .contains("Git metadata is missing"));
            fs::write(metadata_path, metadata).unwrap();
            fs::remove_dir_all(task.worktree_path.as_ref().unwrap()).unwrap();
            assert!(store
                .workspace_root(&source.project_id, Some(&task.id))
                .unwrap_err()
                .contains("Worktree folder is unavailable"));
            assert_eq!(
                store
                    .workspace_root(&source.project_id, Some(&source.id))
                    .unwrap(),
                fixture.root
            );
        }
        assert!(
            crate::create_worktree_task(&store, &task.id, "missing-parent".into())
                .unwrap_err()
                .contains("Worktree folder is unavailable")
        );
        assert_eq!(store.lock().unwrap().sessions().unwrap().len(), 2);
        assert!(!fixture
            .base
            .join("project-worktrees/pandacode-missing-parent")
            .exists());
    }

    struct LegacyWorktreeSession<'a> {
        id: &'a str,
        project_id: &'a str,
        title: &'a str,
        provider: &'a str,
        model: &'a str,
        mode: &'a str,
        archived: bool,
        resume_id: Option<&'a str>,
        worktree_path: Option<&'a Path>,
    }

    fn legacy_worktree_database(path: &Path, version: i64) -> rusqlite::Connection {
        assert!(matches!(version, 3 | 4));
        let db = rusqlite::Connection::open(path).unwrap();
        // v1–v3 are the frozen prefix from the writer cited by stock-v19.sql.
        let audited = include_str!("storage/fixtures/stock-v19.sql");
        let (v3, rest) = audited.split_once("-- v4\n").unwrap();
        db.execute_batch(v3).unwrap();

        if version == 4 {
            // Partial v4 compatibility: the writer adds worktree_path below v4,
            // then normalizes legacy worktrees below v5. This is not a v4 release snapshot.
            let (v4_ddl, _) = rest.split_once("-- v5\n").unwrap();
            db.execute_batch(v4_ddl).unwrap();
            db.pragma_update(None, "user_version", 4).unwrap();
        }

        assert_eq!(
            db.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0)).unwrap(),
            version,
        );
        db
    }

    fn insert_legacy_worktree_session(
        db: &rusqlite::Connection,
        version: i64,
        seed: LegacyWorktreeSession<'_>,
    ) {
        if version == 3 {
            assert!(seed.worktree_path.is_none());
            db.execute(
                "INSERT INTO sessions
                 (id,project_id,title,provider,model,mode,status,created_at,updated_at,archived,resume_id)
                 VALUES(?1,?2,?3,?4,?5,?6,'idle',1,1,?7,?8)",
                rusqlite::params![
                    seed.id, seed.project_id, seed.title, seed.provider, seed.model,
                    seed.mode, seed.archived, seed.resume_id,
                ],
            ).unwrap();
        } else {
            db.execute(
                "INSERT INTO sessions
                 (id,project_id,title,provider,model,mode,status,created_at,updated_at,
                  archived,resume_id,worktree_path)
                 VALUES(?1,?2,?3,?4,?5,?6,'idle',1,1,?7,?8,?9)",
                rusqlite::params![
                    seed.id, seed.project_id, seed.title, seed.provider, seed.model,
                    seed.mode, seed.archived, seed.resume_id,
                    seed.worktree_path.map(|path| path.to_str().unwrap()),
                ],
            ).unwrap();
        }
    }

    #[test]
    fn legacy_worktree_projects_migrate_without_losing_history_or_touching_files() {
        use crate::storage::Store;
        let fixture = Fixture::new(true);
        let first_path = create_worktree(&fixture.root, "kingcode/legacy-task".into()).unwrap();
        let empty_path = create_worktree(&fixture.root, "kingcode/empty-task".into()).unwrap();
        fs::write(first_path.join("unsaved.txt"), "keep uncommitted work").unwrap();

        let database = fixture.base.join("legacy.sqlite");
        let main_id = "main-project";
        let legacy_id = "legacy-project";
        let task_id = "legacy-task";

        {
            let db = legacy_worktree_database(&database, 3);
            for (id, name, path) in [
                (main_id, "Main", fixture.root.as_path()),
                (legacy_id, "Legacy", first_path.as_path()),
                ("empty-project", "Empty", empty_path.as_path()),
            ] {
                db.execute(
                    "INSERT INTO projects(id,name,path) VALUES(?1,?2,?3)",
                    rusqlite::params![id, name, path.to_str().unwrap()],
                ).unwrap();
            }
            insert_legacy_worktree_session(&db, 3, LegacyWorktreeSession {
                id: task_id,
                project_id: legacy_id,
                title: "Keep this title",
                provider: "codex",
                model: "gpt-5.6-sol",
                mode: "plan",
                archived: true,
                resume_id: Some("keep-provider-resume"),
                worktree_path: None,
            });
            db.execute(
                "INSERT INTO messages(session_id,role,content,created_at)
                 VALUES(?1,'user','Keep this conversation',2)",
                [task_id],
            ).unwrap();
            assert_eq!(
                db.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |row| row.get::<_, i64>(0)).unwrap(),
                0,
            );
        }

        {
            let store = Store::open(&database).unwrap();
            assert_eq!(store.projects().unwrap().len(), 1);
            assert_eq!(store.projects().unwrap()[0].id, main_id);
            assert!(store.project(legacy_id).is_err());

            let migrated = store.session(task_id).unwrap();
            assert_eq!(migrated.project_id, main_id);
            assert_eq!(migrated.worktree_path.as_deref(), first_path.to_str());
            assert_eq!(migrated.title, "Keep this title");
            // There is no archive: an archived task is settled when the store opens.
            assert!(!migrated.archived);
            assert_eq!(migrated.task_stage, "completed");
            assert_eq!(migrated.mode, "plan");
            assert_eq!(migrated.resume_id.as_deref(), Some("keep-provider-resume"));
            assert_eq!(
                store.messages(task_id, None).unwrap()[0].content,
                "Keep this conversation"
            );

            let empty = store.sessions().unwrap().into_iter()
                .find(|session| session.worktree_path.as_deref() == empty_path.to_str())
                .unwrap();
            assert_eq!(empty.project_id, main_id);
            assert!(store.messages(&empty.id, None).unwrap().is_empty());
            assert_eq!(
                fs::read_to_string(first_path.join("unsaved.txt")).unwrap(),
                "keep uncommitted work"
            );
            assert_eq!(git_status(&empty_path).unwrap().branch, "kingcode/empty-task");
        }

        let reopened = Store::open(&database).unwrap();
        assert_eq!(reopened.projects().unwrap().len(), 1);
        assert_eq!(reopened.sessions().unwrap().len(), 2);
        assert_eq!(reopened.session(task_id).unwrap().id, task_id);
    }

    #[test]
    fn nested_legacy_worktrees_migrate_directly_to_main_before_or_after_v4_in_any_order() {
        use crate::storage::Store;
        for old_version in [3, 4] {
            for reverse_order in [false, true] {
                let fixture = Fixture::new(true);
                let new_path = create_worktree(&fixture.root, "kingcode/New".into()).unwrap();
                let yo_path = create_worktree(&new_path, "kingcode/Yo".into()).unwrap();
                // New is a linked checkout, never the repository's main root.
                let mut registered = vec![fixture.root.clone(), yo_path.clone()];
                if old_version == 3 {
                    registered.push(new_path.clone());
                }
                assert_eq!(
                    legacy_worktree_parent(&yo_path, &registered),
                    Some(fixture.root.clone()),
                );
                fs::write(yo_path.join("draft.txt"), "preserve nested changes").unwrap();
                let database = fixture.base.join("nested.sqlite");
                let main_id = "main-project";
                let new_task_id = "new-task";
                let yo_task_id = "yo-task";

                {
                    let db = legacy_worktree_database(&database, old_version);
                    db.execute(
                        "INSERT INTO projects(id,name,path) VALUES(?1,'Main',?2)",
                        rusqlite::params![main_id, fixture.root.to_str().unwrap()],
                    ).unwrap();

                    if old_version == 3 {
                        db.execute(
                            "INSERT INTO projects(id,name,path) VALUES(?1,?2,?3)",
                            rusqlite::params![
                                "new-project",
                                if reverse_order { "Z-New" } else { "A-New" },
                                new_path.to_str().unwrap(),
                            ],
                        ).unwrap();
                    }

                    db.execute(
                        "INSERT INTO projects(id,name,path) VALUES(?1,?2,?3)",
                        rusqlite::params![
                            "yo-project",
                            if reverse_order { "A-Yo" } else { "Z-Yo" },
                            yo_path.to_str().unwrap(),
                        ],
                    ).unwrap();

                    insert_legacy_worktree_session(&db, old_version, LegacyWorktreeSession {
                        id: new_task_id,
                        project_id: if old_version == 3 { "new-project" } else { main_id },
                        title: "New",
                        provider: "codex",
                        model: "default",
                        mode: "ask",
                        archived: false,
                        resume_id: None,
                        worktree_path: if old_version == 4 { Some(new_path.as_path()) } else { None },
                    });
                    insert_legacy_worktree_session(&db, old_version, LegacyWorktreeSession {
                        id: yo_task_id,
                        project_id: "yo-project",
                        title: "Yo",
                        provider: "claude",
                        model: "sonnet",
                        mode: "plan",
                        archived: false,
                        resume_id: Some("nested-resume"),
                        worktree_path: None,
                    });
                    db.execute(
                        "INSERT INTO messages(session_id,role,content,created_at)
                         VALUES(?1,'user','Keep nested history',2)",
                        [yo_task_id],
                    ).unwrap();
                    assert_eq!(
                        db.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |row| row.get::<_, i64>(0)).unwrap(),
                        0,
                    );
                }
                {
                    let store = Store::open(&database).unwrap();
                    assert_eq!(
                        store.projects().unwrap().len(),
                        1,
                        "v{old_version}, reverse={reverse_order}"
                    );
                    assert_eq!(store.projects().unwrap()[0].id, main_id);
                    assert_eq!(store.sessions().unwrap().len(), 2);
                    for (task_id, path, title) in [(new_task_id, &new_path, "New"), (yo_task_id, &yo_path, "Yo")] {
                        let migrated = store.session(task_id).unwrap();
                        assert_eq!(migrated.title, title);
                        assert_eq!(migrated.project_id, main_id);
                        assert_eq!(migrated.worktree_path.as_deref(), path.to_str());
                        assert_eq!(
                            store.workspace_root(&main_id, Some(task_id)).unwrap(),
                            *path
                        );
                    }
                    assert_eq!(
                        store.session(yo_task_id).unwrap().resume_id.as_deref(),
                        Some("nested-resume")
                    );
                    assert_eq!(
                        store.messages(yo_task_id, None).unwrap()[0].content,
                        "Keep nested history"
                    );
                    assert_eq!(
                        fs::read_to_string(yo_path.join("draft.txt")).unwrap(),
                        "preserve nested changes"
                    );
                    assert_eq!(
                        store
                            .db
                            .pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))
                            .unwrap(),
                        crate::storage::SCHEMA_VERSION
                    );
                }
                let reopened = Store::open(&database).unwrap();
                assert_eq!(reopened.projects().unwrap().len(), 1);
                assert_eq!(reopened.sessions().unwrap().len(), 2);
            }
        }
    }

    #[test]
    fn legacy_migration_ignores_unregistered_roots_custom_paths_and_unrelated_repositories() {
        let fixture = Fixture::new(true);
        let worktree = create_worktree(&fixture.root, "recognized".into()).unwrap();
        assert_eq!(
            legacy_worktree_parent(&worktree, std::slice::from_ref(&fixture.root)),
            Some(fixture.root.clone())
        );
        assert!(legacy_worktree_parent(&worktree, &[]).is_none());
        let custom = fixture.base.join("custom-worktree");
        fixture.git(&["worktree", "add", "-b", "custom", custom.to_str().unwrap()]);
        assert!(legacy_worktree_parent(&custom, std::slice::from_ref(&fixture.root)).is_none());
        let nested_custom = create_worktree(&custom, "nested-custom".into()).unwrap();
        assert!(
            legacy_worktree_parent(&nested_custom, std::slice::from_ref(&fixture.root)).is_none()
        );
        let unrelated = fixture.base.join("project-worktrees/kingcode-unrelated");
        let other = Fixture::new(true);
        other.git(&[
            "worktree",
            "add",
            "-b",
            "different-repository",
            unrelated.to_str().unwrap(),
        ]);
        assert!(legacy_worktree_parent(&unrelated, std::slice::from_ref(&fixture.root)).is_none());
    }

    #[test]
    fn program_config_keys_cover_drivers_signing_and_transports() {
        let listing = b"core.bare\nfalse\0filter.lfs.process\ngit-lfs\0diff.pdf.textconv\npdftotext\0diff.external\nx\0merge.ours.driver\ntrue\0gpg.program\ngpg2\0gpg.ssh.program\nx\0core.sshcommand\nssh\0core.fsmonitor\n./hook\0credential.helper\nstore\0credential.https://h.helper\nx\0includeif.gitdir:/x.path\ny\0remote.origin.url\next::sh -c x\0remote.up.url\nhttps://h/x\0user.name\nme\0";
        assert_eq!(
            program_config_keys(listing),
            ["core.fsmonitor", "core.sshcommand", "credential.helper", "credential.https://h.helper", "diff.external", "diff.pdf.textconv", "filter.lfs.process", "gpg.program", "gpg.ssh.program", "includeif.gitdir:/x.path", "merge.ours.driver", "remote.origin.url"]
        );
    }


    #[test]
    fn the_allowlist_takes_only_keys_known_to_run_nothing() {
        let listing = b"core.repositoryformatversion\n0\0core.filemode\ntrue\0core.hookspath\n.husky\0remote.origin.url\ngit@github.com:o/r.git\0remote.origin.fetch\n+refs/heads/*:refs/remotes/origin/*\0branch.release-0.3.18.remote\norigin\0branch.feat/x.pushremote\nhttps://github.com/o/r.git\0branch.main.merge\nrefs/heads/main\0user.email\na@b\0commit.gpgsign\nfalse\0submodule.lib.url\nhttps://h/lib\0lfs.repositoryformatversion\n0\0gc.auto\n0\0";
        assert!(program_config_keys(listing).is_empty(), "{:?}", program_config_keys(listing));
        let listing = b"url.ext::sh -c touch% x.insteadof\nhttps://e/\0url.ext::y.pushinsteadof\nhttps://e/\0protocol.allow\nalways\0gpg.ssh.defaultkeycommand\nx\0core.alternaterefscommand\nx\0remote.a.url\ncodecommit::us-east-1://r\0remote.b.url\nevil://h/r\0remote.c.url\n-oProxyCommand=x\0branch.m.remote\next::sh\0submodule.s.update\n!sh\0remote.d.vcs\nx\0core.editor\nx\0commit.gpgsign\nsometimes\0";
        assert_eq!(
            program_config_keys(listing),
            ["branch.m.remote", "commit.gpgsign", "core.alternaterefscommand", "core.editor", "gpg.ssh.defaultkeycommand", "protocol.allow", "remote.a.url", "remote.b.url", "remote.c.url", "remote.d.vcs", "submodule.s.update", "url.ext::sh -c touch% x.insteadof", "url.ext::y.pushinsteadof"]
        );
        assert!(plain_remote_url("ssh://[::1]/repo") && plain_remote_url("HTTPS://h/r") && plain_remote_url("git@github.com:o/r.git") && plain_remote_url("host:repo"));
        assert!(!plain_remote_url("ext::sh") && !plain_remote_url("foo::bar") && !plain_remote_url("hg://h/r"));
        // Round 7: a local-path or file:// remote runs the target repository's receive hooks.
        for local in ["/srv/git/r.git", "../lib", "./x", "r.git", "file:///srv/r.git", "FILE://h/r", "C:\\repo", "C:/repo", "a/b:c", ""] {
            assert!(!plain_remote_url(local), "{local}");
        }
        assert!(plain_remote_name("origin") && plain_remote_name("up-stream") && plain_remote_name("https://h/r"));
        for local in [".", "..", "../x", "/srv/r", "a/b", "file:///r", "-x", ""] {
            assert!(!plain_remote_name(local), "{local}");
        }
        assert_eq!(program_config_keys(b"submodule.lib.url\n../lib\0remote.o.url\n/srv/r\0remote.o.pushurl\nfile:///r\0branch.m.remote\n.\0"), ["branch.m.remote", "remote.o.pushurl", "remote.o.url", "submodule.lib.url"]);
    }

}

#[cfg(test)]
mod superagent_process_guard_tests {
    use super::*;

    #[test]
    fn revoked_process_never_launches() {
        let command = Command::new("an-intentionally-nonexistent-executable");
        let error = run_process_guarded(
            command, "Demand test", 1024, Duration::from_secs(1), || false,
        ).err().expect("revoked launch must fail");
        assert_eq!(error, "Demand test authorization revoked.");
    }

    #[test]
    fn old_desktop_epoch_waiting_for_launch_lease_cannot_spawn() {
        use std::sync::{Arc, atomic::{AtomicU64, Ordering}};
        let epoch = Arc::new(AtomicU64::new(1));
        let worker_epoch = Arc::clone(&epoch);
        let (entered_tx, entered_rx) = mpsc::sync_channel(1);
        let (worker, entered) = crate::providers::with_desktop_provider_launch_lease(|| {
            let worker = thread::spawn(move || {
                crate::providers::observe_next_desktop_launch_contention(entered_tx);
                run_process_guarded(
                    Command::new("an-intentionally-nonexistent-executable"),
                    "Demand test", 1024, Duration::from_secs(1),
                    || worker_epoch.load(Ordering::SeqCst) == 1,
                ).err().expect("old desktop epoch must be refused")
            });
            let entered = entered_rx.recv_timeout(Duration::from_secs(5)).is_ok();
            // Close then reopen while the original invocation is waiting to spawn.
            epoch.store(2, Ordering::SeqCst);
            (worker, entered)
        });
        let error = worker.join().unwrap();
        assert!(entered, "original invocation did not encounter the held launch lease");
        assert_eq!(error, "Demand test authorization revoked.");
    }

    #[cfg(unix)]
    #[test]
    fn ordinary_process_does_not_wait_for_desktop_lease() {
        let (done_tx, done_rx) = mpsc::sync_channel(1);
        let (worker, completed_while_held) = crate::providers::with_desktop_provider_launch_lease(|| {
            let worker = thread::spawn(move || {
                let mut command = Command::new("printf");
                command.arg("ordinary");
                let result = run_process(command, "Ordinary test", 1024, Duration::from_secs(1));
                let _ = done_tx.send(());
                result
            });
            (worker, done_rx.recv_timeout(Duration::from_secs(5)).is_ok())
        });
        let result = worker.join().unwrap().unwrap();
        assert!(completed_while_held, "ordinary process waited for desktop admission");
        assert!(result.status.success());
        assert_eq!(result.stdout.bytes, b"ordinary");
    }

    #[cfg(unix)]
    #[test]
    fn revoked_process_group_is_terminated_while_running() {
        struct ProcessFixture(PathBuf);
        impl Drop for ProcessFixture {
            fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
        }
        let fixture = ProcessFixture(std::env::temp_dir().join(format!("pandacode-guard-{}", uuid::Uuid::new_v4())));
        fs::create_dir(&fixture.0).unwrap();
        let ready = fixture.0.join("ready");
        let pid = || fs::read_to_string(&ready).ok().and_then(|text| text.trim().parse::<i32>().ok()).filter(|pid| *pid > 0);
        let mut command = Command::new("sh");
        command.args(["-c", "printf '%s\\n' \"$$\" > \"$1\"; exec sleep 30", "guard-fixture"]).arg(&ready);
        let error = run_process_guarded(
            command, "Demand test", 1024, Duration::from_secs(3),
            || pid().is_none(),
        ).err().expect("revoked child must be killed");
        // The child itself wrote its PID before the guard denied the running
        // turn. A pre-launch denial or a timeout cannot satisfy this oracle.
        let child = pid().expect("child did not reach its running handshake");
        assert_eq!(error, "Demand test authorization revoked.");
        let probe = unsafe { libc::kill(child, 0) };
        let probe_error = std::io::Error::last_os_error();
        assert_eq!(probe, -1, "child is still alive");
        assert_eq!(probe_error.raw_os_error(), Some(libc::ESRCH));
    }
}

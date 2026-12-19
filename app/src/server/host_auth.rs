//! Local lifecycle for the single active desktop-host bearer token.
//!
//! This module deliberately does not open a network listener. The future remote
//! router should call `verify()` from authentication middleware and should use
//! only the allow-listed host API routes.

use getrandom::getrandom;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
#[cfg(not(windows))]
use std::fs::OpenOptions;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use subtle::ConstantTimeEq;

const SCHEMA_VERSION: u32 = 1;
const TOKEN_PREFIX: &str = "sarthi_host_v1_";
const TOKEN_BYTES: usize = 32;
const MAX_VERIFIER_FILE_BYTES: u64 = 4096;

#[derive(Clone, Debug)]
pub struct HostTokenStore {
    path: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TokenStatus {
    pub created_at_unix_secs: u64,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredVerifier {
    schema_version: u32,
    token_sha256: String,
    created_at_unix_secs: u64,
}

impl HostTokenStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// Create a token only if there is no active verifier already stored.
    /// The raw token is returned exactly once and is never written to disk.
    pub fn create(&self) -> io::Result<String> {
        if self.read_record()?.is_some() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "a host token is already configured; use `host-token rotate` to replace it",
            ));
        }
        self.rotate()
    }

    /// Generate and persist a new token. The previous token is invalidated as
    /// soon as the atomic replacement completes.
    pub fn rotate(&self) -> io::Result<String> {
        let mut entropy = [0_u8; TOKEN_BYTES];
        getrandom(&mut entropy).map_err(|error| {
            io::Error::other(format!("operating-system random generator failed: {error}"))
        })?;

        let token = format!("{TOKEN_PREFIX}{}", encode_hex(&entropy));
        let digest = Sha256::digest(token.as_bytes());
        let record = StoredVerifier {
            schema_version: SCHEMA_VERSION,
            token_sha256: encode_hex(digest.as_slice()),
            created_at_unix_secs: now_unix_secs()?,
        };
        self.write_record(&record)?;
        Ok(token)
    }

    /// Revoke the active token. This is idempotent and also removes a corrupt
    /// verifier file so an administrator can recover from invalid state.
    pub fn revoke(&self) -> io::Result<bool> {
        #[cfg(windows)]
        {
            windows_acl::revoke_verifier(&self.path)
        }
        #[cfg(not(windows))]
        {
            match fs::symlink_metadata(&self.path) {
                Ok(metadata) => {
                    if metadata.is_dir() {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidInput,
                            "host-token path points to a directory, not a verifier file",
                        ));
                    }
                    validate_parent_directory(parent_directory(&self.path))?;
                    fs::remove_file(&self.path)?;
                    sync_parent_directory(&self.path)?;
                    Ok(true)
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
                Err(error) => Err(error),
            }
        }
    }

    /// Verify a presented bearer token against the stored SHA-256 verifier.
    /// The record is re-read on every check, so rotation/revocation takes
    /// effect without restarting the desktop process.
    pub fn verify(&self, candidate: &str) -> io::Result<bool> {
        if !is_well_formed_token(candidate) {
            return Ok(false);
        }
        let Some(record) = self.read_record()? else {
            return Ok(false);
        };
        let expected = decode_hash(&record.token_sha256).map_err(invalid_data)?;
        let actual = Sha256::digest(candidate.as_bytes());
        Ok(bool::from(actual.as_slice().ct_eq(expected.as_slice())))
    }

    pub fn status(&self) -> io::Result<Option<TokenStatus>> {
        Ok(self.read_record()?.map(|record| TokenStatus {
            created_at_unix_secs: record.created_at_unix_secs,
        }))
    }

    fn read_record(&self) -> io::Result<Option<StoredVerifier>> {
        let Some(bytes) = self.read_verifier_bytes()? else {
            return Ok(None);
        };
        let record: StoredVerifier = serde_json::from_slice(&bytes).map_err(invalid_data)?;
        if record.schema_version != SCHEMA_VERSION {
            return Err(invalid_data(
                "unsupported host-token verifier schema version",
            ));
        }
        decode_hash(&record.token_sha256).map_err(invalid_data)?;
        Ok(Some(record))
    }

    #[cfg(windows)]
    fn read_verifier_bytes(&self) -> io::Result<Option<Vec<u8>>> {
        windows_acl::read_verified_verifier_bytes(&self.path, MAX_VERIFIER_FILE_BYTES)
    }

    #[cfg(not(windows))]
    fn read_verifier_bytes(&self) -> io::Result<Option<Vec<u8>>> {
        let metadata = match fs::symlink_metadata(&self.path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };

        if metadata.file_type().is_symlink()
            || metadata_is_reparse_point(&metadata)
            || !metadata.is_file()
        {
            return Err(invalid_data(
                "host-token verifier must be a regular, non-symlink file",
            ));
        }
        if metadata.len() > MAX_VERIFIER_FILE_BYTES {
            return Err(invalid_data(
                "host-token verifier file is unexpectedly large",
            ));
        }
        let parent = parent_directory(&self.path);
        enforce_existing_file_permissions(&self.path, &metadata)?;
        let parent_metadata = validate_parent_directory(parent)?;
        enforce_existing_directory_permissions(parent, &parent_metadata)?;

        fs::read(&self.path).map(Some)
    }

    fn write_record(&self, record: &StoredVerifier) -> io::Result<()> {
        let serialized = serde_json::to_vec_pretty(record).map_err(invalid_data)?;
        let parent = parent_directory(&self.path);
        ensure_private_directory(parent)?;
        #[cfg(windows)]
        windows_acl::preflight_existing_verifier(&self.path)?;

        let file_name = self.path.file_name().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "host-token path must name a file",
            )
        })?;
        let file_name = file_name.to_string_lossy();

        // Create the temporary file in the same private directory so the final
        // rename is atomic on supported local filesystems.
        for _ in 0..8 {
            let mut suffix = [0_u8; 8];
            getrandom(&mut suffix).map_err(|error| {
                io::Error::other(format!("operating-system random generator failed: {error}"))
            })?;
            let temporary_path = parent.join(format!(".{file_name}.{}.tmp", encode_hex(&suffix)));
            #[cfg(windows)]
            let mut file = match windows_acl::create_private_temp_file(&temporary_path) {
                Ok(file) => file,
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            };
            #[cfg(not(windows))]
            let mut file = {
                let mut options = OpenOptions::new();
                options.write(true).create_new(true);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::OpenOptionsExt;
                    options.mode(0o600);
                }
                match options.open(&temporary_path) {
                    Ok(file) => file,
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                    Err(error) => return Err(error),
                }
            };

            let result = (|| -> io::Result<()> {
                file.write_all(&serialized)?;
                file.sync_all()?;
                #[cfg(windows)]
                {
                    windows_acl::replace_open_file_atomic(file, &self.path)?;
                }
                #[cfg(not(windows))]
                {
                    drop(file);
                    enforce_file_permissions(&temporary_path)?;
                    replace_verifier_file(&temporary_path, &self.path)?;
                }
                sync_parent_directory(&self.path)?;
                Ok(())
            })();
            if result.is_err() {
                let _ = fs::remove_file(&temporary_path);
            }
            return result;
        }

        Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "could not allocate a unique host-token temporary file",
        ))
    }
}

/// Handle the local `host-token` CLI. The CLI is intentionally separate from
/// HTTP routes, and does not start or change the desktop's network listener.
pub fn run_cli(args: &[String], store: &HostTokenStore) -> Result<(), Box<dyn std::error::Error>> {
    match args {
        [command] if command.as_str() == "create" => {
            let token = store.create()?;
            print_one_time_token(&token);
        }
        [command] if command.as_str() == "rotate" => {
            let token = store.rotate()?;
            print_one_time_token(&token);
            eprintln!("The previously active host token is now invalid.");
        }
        [command] if command.as_str() == "revoke" => {
            if store.revoke()? {
                println!("Desktop host token revoked.");
            } else {
                println!("No active desktop host token was configured.");
            }
        }
        [command] if command.as_str() == "status" => match store.status()? {
            Some(status) => {
                println!("Host token configured: yes");
                println!("Created at (Unix seconds): {}", status.created_at_unix_secs);
            }
            None => println!("Host token configured: no"),
        },
        _ => {
            println!(
                "Usage:\n  free-ai-studio host-token create\n  free-ai-studio host-token rotate\n  free-ai-studio host-token status\n  free-ai-studio host-token revoke"
            );
        }
    }
    Ok(())
}

fn print_one_time_token(token: &str) {
    println!("Desktop host token (shown once; keep it private):\n{token}");
    println!("The raw token is not saved to disk or included in application logs.");
    println!(
        "Store it in the Android app's encrypted host-token setting when that mode is implemented."
    );
}

fn is_well_formed_token(token: &str) -> bool {
    let Some(suffix) = token.strip_prefix(TOKEN_PREFIX) else {
        return false;
    };
    suffix.len() == TOKEN_BYTES * 2
        && suffix
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        output.push(HEX[(byte >> 4) as usize] as char);
        output.push(HEX[(byte & 0x0f) as usize] as char);
    }
    output
}

fn decode_hash(value: &str) -> Result<[u8; 32], &'static str> {
    if value.len() != 64 {
        return Err(
            "stored host-token hash must contain exactly 64 lowercase hexadecimal characters",
        );
    }
    let mut decoded = [0_u8; 32];
    let bytes = value.as_bytes();
    for index in 0..32 {
        let high = hex_nibble(bytes[index * 2])
            .ok_or("stored host-token hash is not lowercase hexadecimal")?;
        let low = hex_nibble(bytes[index * 2 + 1])
            .ok_or("stored host-token hash is not lowercase hexadecimal")?;
        decoded[index] = (high << 4) | low;
    }
    Ok(decoded)
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

fn now_unix_secs() -> io::Result<u64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .map_err(io::Error::other)
}

fn parent_directory(path: &Path) -> &Path {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

fn invalid_data(message: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.to_string())
}

fn ensure_private_directory(path: &Path) -> io::Result<()> {
    fs::create_dir_all(path)?;
    let _ = validate_parent_directory(path)?;
    enforce_directory_permissions(path)
}

fn validate_parent_directory(path: &Path) -> io::Result<fs::Metadata> {
    let metadata = fs::symlink_metadata(path)?;
    if metadata.file_type().is_symlink()
        || metadata_is_reparse_point(&metadata)
        || !metadata.is_dir()
    {
        return Err(invalid_data(
            "host-token parent must be a regular directory, not a symlink",
        ));
    }
    Ok(metadata)
}

fn metadata_is_reparse_point(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        windows_acl::is_reparse_point(metadata)
    }
    #[cfg(not(windows))]
    {
        let _ = metadata;
        false
    }
}

#[cfg(unix)]
fn enforce_directory_permissions(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))
}

#[cfg(windows)]
fn enforce_directory_permissions(path: &Path) -> io::Result<()> {
    windows_acl::secure_directory(path)
}

#[cfg(not(any(unix, windows)))]
fn enforce_directory_permissions(_path: &Path) -> io::Result<()> {
    Err(unsupported_permission_platform())
}

#[cfg(unix)]
fn enforce_file_permissions(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))
}

#[cfg(windows)]
#[allow(dead_code)]
fn enforce_file_permissions(path: &Path) -> io::Result<()> {
    windows_acl::secure_file(path)
}

#[cfg(not(any(unix, windows)))]
fn enforce_file_permissions(_path: &Path) -> io::Result<()> {
    Err(unsupported_permission_platform())
}

#[cfg(unix)]
fn enforce_existing_file_permissions(path: &Path, metadata: &fs::Metadata) -> io::Result<()> {
    let _ = path;
    use std::os::unix::fs::PermissionsExt;
    if metadata.permissions().mode() & 0o077 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "host-token verifier permissions are too broad; set the file mode to 600",
        ));
    }
    Ok(())
}

#[cfg(windows)]
#[allow(dead_code)]
fn enforce_existing_file_permissions(path: &Path, _metadata: &fs::Metadata) -> io::Result<()> {
    windows_acl::validate_file(path)
}

#[cfg(not(any(unix, windows)))]
fn enforce_existing_file_permissions(_path: &Path, _metadata: &fs::Metadata) -> io::Result<()> {
    Err(unsupported_permission_platform())
}

#[cfg(unix)]
fn enforce_existing_directory_permissions(path: &Path, metadata: &fs::Metadata) -> io::Result<()> {
    let _ = path;
    use std::os::unix::fs::PermissionsExt;
    if metadata.permissions().mode() & 0o077 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "host-token directory permissions are too broad; set the directory mode to 700",
        ));
    }
    Ok(())
}

#[cfg(windows)]
#[allow(dead_code)]
fn enforce_existing_directory_permissions(path: &Path, _metadata: &fs::Metadata) -> io::Result<()> {
    windows_acl::validate_directory(path)
}

#[cfg(not(any(unix, windows)))]
fn enforce_existing_directory_permissions(
    _path: &Path,
    _metadata: &fs::Metadata,
) -> io::Result<()> {
    Err(unsupported_permission_platform())
}

#[cfg(not(any(unix, windows)))]
fn unsupported_permission_platform() -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        "host-token filesystem permission enforcement is not supported on this platform",
    )
}

#[cfg(not(windows))]
fn replace_verifier_file(temporary_path: &Path, destination: &Path) -> io::Result<()> {
    fs::rename(temporary_path, destination)
}

#[cfg(unix)]
fn sync_parent_directory(path: &Path) -> io::Result<()> {
    fs::File::open(parent_directory(path))?.sync_all()
}

#[cfg(not(unix))]
fn sync_parent_directory(_path: &Path) -> io::Result<()> {
    Ok(())
}

#[cfg(windows)]
mod windows_acl {
    use super::invalid_data;
    use std::ffi::OsStr;
    use std::fs::{self, File};
    use std::io::{self, Read};
    use std::mem::size_of;
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::fs::MetadataExt;
    use std::os::windows::io::{AsRawHandle, FromRawHandle};
    use std::path::Path;
    use windows_sys::core::BOOL;
    use windows_sys::Win32::Foundation::{
        CloseHandle, LocalFree, ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, GENERIC_WRITE, HANDLE,
        HLOCAL, INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::Security::Authorization::{
        ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
        GetSecurityInfo, SetSecurityInfo, SDDL_REVISION_1, SE_FILE_OBJECT,
    };
    use windows_sys::Win32::Security::{
        AclSizeInformation, GetAce, GetAclInformation, GetSecurityDescriptorControl,
        GetSecurityDescriptorDacl, GetTokenInformation, IsValidSecurityDescriptor, TokenUser,
        ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, ACL_SIZE_INFORMATION, DACL_SECURITY_INFORMATION,
        INHERITED_ACE, PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
        SE_DACL_PROTECTED, TOKEN_QUERY, TOKEN_USER,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FileDispositionInfo, FileRenameInfoEx, SetFileInformationByHandle, CREATE_NEW,
        DELETE, FILE_ALL_ACCESS, FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_REPARSE_POINT,
        FILE_DISPOSITION_INFO, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_READ_ATTRIBUTES, FILE_READ_DATA, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
        OPEN_EXISTING, READ_CONTROL, WRITE_DAC,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    const SYSTEM_SID: &str = "S-1-5-18";
    const ACCESS_ALLOWED_ACE_TYPE: u8 = 0;
    const FILE_RENAME_FLAG_REPLACE_IF_EXISTS: u32 = 0x0000_0001;
    const FILE_RENAME_FLAG_POSIX_SEMANTICS: u32 = 0x0000_0002;

    #[repr(C)]
    struct FileRenameInfoExBuffer {
        flags: u32,
        root_directory: HANDLE,
        file_name_length: u32,
        file_name: [u16; 1],
    }

    pub(super) fn is_reparse_point(metadata: &fs::Metadata) -> bool {
        metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
            || metadata.file_type().is_symlink()
    }

    fn wide(value: &OsStr) -> Vec<u16> {
        value.encode_wide().chain(std::iter::once(0)).collect()
    }

    fn open_handle(path: &Path, access: u32, directory: bool) -> io::Result<File> {
        let path_wide = wide(path.as_os_str());
        let flags = FILE_FLAG_OPEN_REPARSE_POINT
            | if directory {
                FILE_FLAG_BACKUP_SEMANTICS
            } else {
                0
            };
        unsafe {
            let handle = CreateFileW(
                path_wide.as_ptr(),
                access,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                std::ptr::null(),
                OPEN_EXISTING,
                flags,
                std::ptr::null_mut(),
            );
            if handle.is_null() || handle == INVALID_HANDLE_VALUE {
                return Err(io::Error::last_os_error());
            }
            Ok(File::from_raw_handle(handle))
        }
    }

    fn sid_to_string(sid: PSID) -> io::Result<String> {
        if sid.is_null() {
            return Err(invalid_data("security identifier is missing"));
        }
        unsafe {
            let mut raw: *mut u16 = std::ptr::null_mut();
            if ConvertSidToStringSidW(sid, &mut raw) == 0 {
                return Err(io::Error::last_os_error());
            }
            if raw.is_null() {
                return Err(invalid_data("security identifier could not be formatted"));
            }
            let mut length = 0usize;
            while *raw.add(length) != 0 {
                length += 1;
            }
            let text = String::from_utf16_lossy(std::slice::from_raw_parts(raw, length));
            LocalFree(raw as HLOCAL);
            Ok(text)
        }
    }

    pub(super) fn current_user_sid_string() -> io::Result<String> {
        unsafe {
            let mut token: HANDLE = std::ptr::null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                return Err(io::Error::last_os_error());
            }
            let result = (|| -> io::Result<String> {
                let mut needed = 0u32;
                GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut needed);
                if needed == 0 {
                    return Err(io::Error::last_os_error());
                }
                let mut buffer = vec![0u8; needed as usize];
                if GetTokenInformation(
                    token,
                    TokenUser,
                    buffer.as_mut_ptr().cast(),
                    needed,
                    &mut needed,
                ) == 0
                {
                    return Err(io::Error::last_os_error());
                }
                let token_user = &*(buffer.as_ptr() as *const TOKEN_USER);
                sid_to_string(token_user.User.Sid)
            })();
            CloseHandle(token);
            result
        }
    }

    struct OwnedSecurityDescriptor(PSECURITY_DESCRIPTOR);

    impl Drop for OwnedSecurityDescriptor {
        fn drop(&mut self) {
            unsafe {
                if !self.0.is_null() {
                    LocalFree(self.0 as HLOCAL);
                }
            }
        }
    }

    fn private_descriptor(is_directory: bool) -> io::Result<OwnedSecurityDescriptor> {
        let user_sid = current_user_sid_string()?;
        let sddl = if is_directory {
            format!("D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;{user_sid})")
        } else {
            format!("D:P(A;;FA;;;SY)(A;;FA;;;{user_sid})")
        };
        let sddl_wide: Vec<u16> = sddl.encode_utf16().chain(std::iter::once(0)).collect();
        let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        unsafe {
            if ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl_wide.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                std::ptr::null_mut(),
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
        }
        if descriptor.is_null() {
            return Err(invalid_data(
                "failed to build host-token security descriptor",
            ));
        }
        Ok(OwnedSecurityDescriptor(descriptor))
    }

    fn descriptor_dacl(descriptor: PSECURITY_DESCRIPTOR) -> io::Result<*mut ACL> {
        unsafe {
            let mut present: BOOL = 0;
            let mut dacl: *mut ACL = std::ptr::null_mut();
            let mut defaulted: BOOL = 0;
            if GetSecurityDescriptorDacl(descriptor, &mut present, &mut dacl, &mut defaulted) == 0 {
                return Err(io::Error::last_os_error());
            }
            if present == 0 || dacl.is_null() {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "host-token security descriptor does not contain a DACL",
                ));
            }
            Ok(dacl)
        }
    }

    struct AceEntry {
        ace_type: u8,
        flags: u32,
        mask: u32,
        sid: String,
    }

    struct DaclSummary {
        protected: bool,
        entries: Vec<AceEntry>,
    }

    fn read_handle_dacl(handle: HANDLE) -> io::Result<DaclSummary> {
        let mut dacl: *mut ACL = std::ptr::null_mut();
        let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        let status = unsafe {
            GetSecurityInfo(
                handle,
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
            return Err(io::Error::from_raw_os_error(status as i32));
        }
        let owned = OwnedSecurityDescriptor(descriptor);
        unsafe {
            if owned.0.is_null() || IsValidSecurityDescriptor(owned.0) == 0 {
                return Err(invalid_data("host-token security descriptor is invalid"));
            }
            let mut control: u16 = 0;
            let mut revision = 0u32;
            if GetSecurityDescriptorControl(owned.0, &mut control, &mut revision) == 0 {
                return Err(io::Error::last_os_error());
            }
            let protected = control & SE_DACL_PROTECTED != 0;
            if dacl.is_null() {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "host-token ACL is missing or NULL",
                ));
            }
            let mut info: ACL_SIZE_INFORMATION = std::mem::zeroed();
            if GetAclInformation(
                dacl,
                (&mut info as *mut ACL_SIZE_INFORMATION).cast(),
                size_of::<ACL_SIZE_INFORMATION>() as u32,
                AclSizeInformation,
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            let mut entries = Vec::with_capacity(info.AceCount as usize);
            for index in 0..info.AceCount {
                let mut ace_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
                if GetAce(dacl, index, &mut ace_ptr) == 0 {
                    return Err(io::Error::last_os_error());
                }
                if ace_ptr.is_null() {
                    return Err(invalid_data("host-token ACL contains an invalid ACE"));
                }
                let header = &*(ace_ptr as *const ACE_HEADER);
                if (header.AceSize as usize) < size_of::<ACE_HEADER>() {
                    return Err(invalid_data("host-token ACL contains a malformed ACE"));
                }
                if header.AceType == ACCESS_ALLOWED_ACE_TYPE {
                    if (header.AceSize as usize) < size_of::<ACCESS_ALLOWED_ACE>() {
                        return Err(invalid_data("host-token ACL contains a malformed ACE"));
                    }
                    let ace = &*(ace_ptr as *const ACCESS_ALLOWED_ACE);
                    let sid = (&ace.SidStart as *const u32) as PSID;
                    entries.push(AceEntry {
                        ace_type: header.AceType,
                        flags: header.AceFlags as u32,
                        mask: ace.Mask,
                        sid: sid_to_string(sid)?,
                    });
                } else {
                    entries.push(AceEntry {
                        ace_type: header.AceType,
                        flags: header.AceFlags as u32,
                        mask: 0,
                        sid: String::new(),
                    });
                }
            }
            Ok(DaclSummary { protected, entries })
        }
    }

    fn validate_handle_dacl(handle: HANDLE, label: &str) -> io::Result<()> {
        let user_sid = current_user_sid_string()?;
        let summary = read_handle_dacl(handle)?;
        if !summary.protected {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!(
                    "{label} permissions are too broad: the DACL is not protected from inheritance"
                ),
            ));
        }
        let mut has_user = false;
        let mut has_system = false;
        for entry in &summary.entries {
            if entry.ace_type != ACCESS_ALLOWED_ACE_TYPE || entry.flags & INHERITED_ACE != 0 {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    format!("{label} ACL contains an unexpected ACE"),
                ));
            }
            if entry.sid != user_sid && entry.sid != SYSTEM_SID {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    format!("{label} ACL grants access to an unexpected identity"),
                ));
            }
            if entry.mask != FILE_ALL_ACCESS {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    format!("{label} ACL contains unexpected access rights"),
                ));
            }
            if entry.sid == user_sid {
                has_user = true;
            }
            if entry.sid == SYSTEM_SID {
                has_system = true;
            }
        }
        if !has_user || !has_system {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("{label} ACL is missing a required identity"),
            ));
        }
        Ok(())
    }

    fn ensure_regular_file_handle(file: &File, label: &str) -> io::Result<fs::Metadata> {
        let metadata = file.metadata()?;
        if is_reparse_point(&metadata) || !metadata.is_file() {
            return Err(invalid_data(format!(
                "{label} must be a regular, non-symlink file"
            )));
        }
        Ok(metadata)
    }

    fn ensure_directory_handle(file: &File, label: &str) -> io::Result<()> {
        let metadata = file.metadata()?;
        if is_reparse_point(&metadata) || !metadata.is_dir() {
            return Err(invalid_data(format!(
                "{label} must be a regular directory, not a symlink"
            )));
        }
        Ok(())
    }

    fn apply_private_dacl(handle: HANDLE, is_directory: bool, label: &str) -> io::Result<()> {
        let descriptor = private_descriptor(is_directory)?;
        let dacl = descriptor_dacl(descriptor.0)?;
        let status = unsafe {
            SetSecurityInfo(
                handle,
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                dacl,
                std::ptr::null(),
            )
        };
        if status != 0 {
            return Err(io::Error::from_raw_os_error(status as i32));
        }
        validate_handle_dacl(handle, label)
    }

    pub(super) fn secure_directory(path: &Path) -> io::Result<()> {
        let directory = open_handle(path, READ_CONTROL | WRITE_DAC | FILE_READ_ATTRIBUTES, true)?;
        ensure_directory_handle(&directory, "host-token parent")?;
        apply_private_dacl(
            directory.as_raw_handle() as HANDLE,
            true,
            "host-token directory",
        )
    }

    pub(super) fn validate_directory(path: &Path) -> io::Result<()> {
        let directory = open_handle(path, READ_CONTROL | FILE_READ_ATTRIBUTES, true)?;
        ensure_directory_handle(&directory, "host-token parent")?;
        validate_handle_dacl(directory.as_raw_handle() as HANDLE, "host-token directory")
    }

    #[allow(dead_code)]
    pub(super) fn secure_file(path: &Path) -> io::Result<()> {
        let file = open_handle(path, READ_CONTROL | WRITE_DAC | FILE_READ_ATTRIBUTES, false)?;
        ensure_regular_file_handle(&file, "host-token verifier")?;
        apply_private_dacl(file.as_raw_handle() as HANDLE, false, "host-token verifier")
    }

    pub(super) fn validate_file(path: &Path) -> io::Result<()> {
        let file = open_handle(path, READ_CONTROL | FILE_READ_ATTRIBUTES, false)?;
        validate_verifier_file_handle(&file)
    }

    pub(super) fn validate_verifier_file_handle(file: &File) -> io::Result<()> {
        ensure_regular_file_handle(file, "host-token verifier")?;
        validate_handle_dacl(file.as_raw_handle() as HANDLE, "host-token verifier")
    }

    pub(super) fn secure_temporary_file(file: &File) -> io::Result<()> {
        ensure_regular_file_handle(file, "host-token temporary file")?;
        apply_private_dacl(
            file.as_raw_handle() as HANDLE,
            false,
            "host-token temporary file",
        )
    }

    pub(super) fn create_private_temp_file(path: &Path) -> io::Result<File> {
        let path_wide = wide(path.as_os_str());
        unsafe {
            let handle = CreateFileW(
                path_wide.as_ptr(),
                GENERIC_WRITE | READ_CONTROL | WRITE_DAC | DELETE | FILE_READ_ATTRIBUTES,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                std::ptr::null(),
                CREATE_NEW,
                FILE_ATTRIBUTE_NORMAL,
                std::ptr::null_mut(),
            );
            if handle.is_null() || handle == INVALID_HANDLE_VALUE {
                return Err(io::Error::last_os_error());
            }
            let file = File::from_raw_handle(handle);
            if let Err(error) = secure_temporary_file(&file) {
                drop(file);
                let _ = fs::remove_file(path);
                return Err(error);
            }
            Ok(file)
        }
    }

    pub(super) fn preflight_existing_verifier(path: &Path) -> io::Result<()> {
        match fs::symlink_metadata(path) {
            Ok(metadata) => {
                if is_reparse_point(&metadata) || !metadata.is_file() {
                    return Err(invalid_data(
                        "host-token verifier must be a regular, non-symlink file",
                    ));
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        }
        validate_file(path)
    }

    pub(super) fn read_verified_verifier_bytes(
        path: &Path,
        max_bytes: u64,
    ) -> io::Result<Option<Vec<u8>>> {
        let metadata = match fs::symlink_metadata(path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        if is_reparse_point(&metadata) || !metadata.is_file() {
            return Err(invalid_data(
                "host-token verifier must be a regular, non-symlink file",
            ));
        }
        if metadata.len() > max_bytes {
            return Err(invalid_data(
                "host-token verifier file is unexpectedly large",
            ));
        }
        let file = match open_handle(
            path,
            FILE_READ_DATA | READ_CONTROL | FILE_READ_ATTRIBUTES,
            false,
        ) {
            Ok(file) => file,
            Err(error)
                if matches!(
                    error.raw_os_error(),
                    Some(code)
                        if code == ERROR_FILE_NOT_FOUND as i32
                            || code == ERROR_PATH_NOT_FOUND as i32
                ) =>
            {
                return Ok(None);
            }
            Err(error) => return Err(error),
        };
        let handle_metadata = ensure_regular_file_handle(&file, "host-token verifier")?;
        if handle_metadata.len() > max_bytes {
            return Err(invalid_data(
                "host-token verifier file is unexpectedly large",
            ));
        }
        validate_handle_dacl(file.as_raw_handle() as HANDLE, "host-token verifier")?;
        validate_directory(super::parent_directory(path))?;
        let mut bytes = Vec::new();
        let mut limited = file.take(max_bytes.saturating_add(1));
        limited.read_to_end(&mut bytes)?;
        if bytes.len() as u64 > max_bytes {
            return Err(invalid_data(
                "host-token verifier file is unexpectedly large",
            ));
        }
        Ok(Some(bytes))
    }

    pub(super) fn revoke_verifier(path: &Path) -> io::Result<bool> {
        let metadata = match fs::symlink_metadata(path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error),
        };
        if metadata.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "host-token path points to a directory, not a verifier file",
            ));
        }
        if is_reparse_point(&metadata) || !metadata.is_file() {
            return Err(invalid_data(
                "host-token verifier must be a regular, non-symlink file",
            ));
        }
        validate_directory(super::parent_directory(path))?;
        let file = open_handle(path, DELETE | READ_CONTROL | FILE_READ_ATTRIBUTES, false)?;
        ensure_regular_file_handle(&file, "host-token verifier")?;
        validate_handle_dacl(file.as_raw_handle() as HANDLE, "host-token verifier")?;
        let disposition = FILE_DISPOSITION_INFO { DeleteFile: true };
        let status = unsafe {
            SetFileInformationByHandle(
                file.as_raw_handle() as HANDLE,
                FileDispositionInfo,
                (&disposition as *const FILE_DISPOSITION_INFO) as *const std::ffi::c_void,
                size_of::<FILE_DISPOSITION_INFO>() as u32,
            )
        };
        if status == 0 {
            return Err(io::Error::last_os_error());
        }
        drop(file);
        match fs::symlink_metadata(path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(true),
            Ok(_) => Err(io::Error::other(
                "host-token verifier was not removed after revocation",
            )),
            Err(error) => Err(error),
        }
    }

    pub(super) fn replace_open_file_atomic(
        temporary_file: File,
        destination: &Path,
    ) -> io::Result<()> {
        let destination_wide: Vec<u16> = destination.as_os_str().encode_wide().collect();
        let file_name_bytes = destination_wide
            .len()
            .checked_mul(size_of::<u16>())
            .ok_or_else(|| invalid_data("host-token destination path is too long"))?;
        let header_size = std::mem::offset_of!(FileRenameInfoExBuffer, file_name);
        // Keep a trailing NUL WCHAR after the counted name. Windows may scan
        // for the terminator even though FileNameLength excludes it.
        let total_size = header_size
            .checked_add(file_name_bytes)
            .and_then(|size| size.checked_add(size_of::<u16>()))
            .ok_or_else(|| invalid_data("host-token destination path is too long"))?;
        let mut buffer = vec![0u64; total_size.div_ceil(size_of::<u64>())];
        let base = buffer.as_mut_ptr() as *mut u8;
        unsafe {
            let info = base as *mut FileRenameInfoExBuffer;
            (*info).flags = FILE_RENAME_FLAG_REPLACE_IF_EXISTS | FILE_RENAME_FLAG_POSIX_SEMANTICS;
            (*info).root_directory = std::ptr::null_mut();
            (*info).file_name_length = file_name_bytes as u32;
            std::ptr::copy_nonoverlapping(
                destination_wide.as_ptr() as *const u8,
                base.add(header_size),
                file_name_bytes,
            );
        }
        let status = unsafe {
            SetFileInformationByHandle(
                temporary_file.as_raw_handle() as HANDLE,
                FileRenameInfoEx,
                buffer.as_ptr().cast(),
                total_size as u32,
            )
        };
        if status == 0 {
            return Err(io::Error::last_os_error());
        }
        // Close the temporary handle before validating the replacement. This
        // also completes any pending POSIX-semantics rename bookkeeping.
        drop(temporary_file);
        validate_file(destination)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    struct TestStore {
        directory: PathBuf,
        store: HostTokenStore,
    }

    impl TestStore {
        fn new() -> Self {
            let directory =
                std::env::temp_dir().join(format!("sarthi-host-auth-{}", Uuid::new_v4()));
            fs::create_dir_all(&directory).expect("create test directory");
            enforce_directory_permissions(&directory).expect("secure test directory");
            let store = HostTokenStore::new(directory.join("host-auth.json"));
            Self { directory, store }
        }
    }

    impl Drop for TestStore {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.directory);
        }
    }

    #[test]
    fn create_persists_only_a_verifier_and_token_verifies() {
        let fixture = TestStore::new();
        let token = fixture.store.create().expect("create token");
        assert!(token.starts_with(TOKEN_PREFIX));
        assert_eq!(token.len(), TOKEN_PREFIX.len() + TOKEN_BYTES * 2);
        assert!(fixture.store.verify(&token).expect("verify token"));

        let stored = fs::read_to_string(&fixture.store.path).expect("read verifier");
        assert!(!stored.contains(&token), "raw token must never be stored");
        assert!(stored.contains("token_sha256"));
    }

    #[cfg(unix)]
    #[test]
    fn created_verifier_file_and_directory_are_private() {
        use std::os::unix::fs::PermissionsExt;
        let fixture = TestStore::new();
        fixture.store.create().expect("create token");
        let dir_mode = fs::metadata(&fixture.directory)
            .expect("directory metadata")
            .permissions()
            .mode()
            & 0o777;
        let file_mode = fs::metadata(&fixture.store.path)
            .expect("file metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(dir_mode, 0o700);
        assert_eq!(file_mode, 0o600);
    }

    #[test]
    fn incorrect_and_malformed_tokens_are_rejected() {
        let fixture = TestStore::new();
        fixture.store.create().expect("create token");
        assert!(!fixture
            .store
            .verify("wrong")
            .expect("reject malformed token"));
        let almost_valid = format!("{TOKEN_PREFIX}{}", "a".repeat(TOKEN_BYTES * 2));
        assert!(!fixture
            .store
            .verify(&almost_valid)
            .expect("reject wrong token"));
    }

    #[test]
    fn create_refuses_to_overwrite_an_active_token() {
        let fixture = TestStore::new();
        let first = fixture.store.create().expect("create first token");
        assert_eq!(
            fixture.store.create().unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert!(fixture
            .store
            .verify(&first)
            .expect("first token remains active"));
    }

    #[test]
    fn rotation_invalidates_the_previous_token() {
        let fixture = TestStore::new();
        let first = fixture.store.create().expect("create first token");
        let second = fixture.store.rotate().expect("rotate token");
        assert_ne!(first, second);
        assert!(!fixture.store.verify(&first).expect("old token check"));
        assert!(fixture.store.verify(&second).expect("new token check"));
    }

    #[test]
    fn revoke_is_idempotent_and_invalidates_tokens() {
        let fixture = TestStore::new();
        let token = fixture.store.create().expect("create token");
        assert!(fixture.store.revoke().expect("revoke token"));
        assert!(!fixture.store.verify(&token).expect("revoked token check"));
        assert!(!fixture.store.revoke().expect("second revoke"));
    }

    #[test]
    fn status_exposes_metadata_but_not_the_secret() {
        let fixture = TestStore::new();
        assert!(fixture.store.status().expect("empty status").is_none());
        let token = fixture.store.create().expect("create token");
        let status = fixture.store.status().expect("configured status").unwrap();
        assert!(status.created_at_unix_secs > 0);
        assert!(!format!("{status:?}").contains(&token));
    }

    #[test]
    fn corrupt_verifier_fails_closed() {
        let fixture = TestStore::new();
        fs::create_dir_all(fixture.store.path.parent().unwrap()).expect("test directory exists");
        fs::write(&fixture.store.path, b"not-json").expect("write corruption");
        enforce_file_permissions(&fixture.store.path).expect("secure corrupt file");
        assert_eq!(
            fixture
                .store
                .verify(&format!("{TOKEN_PREFIX}{}", "a".repeat(64)))
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidData
        );
    }

    #[cfg(unix)]
    #[test]
    fn permissive_parent_directory_is_rejected() {
        use std::os::unix::fs::PermissionsExt;
        let fixture = TestStore::new();
        fixture.store.create().expect("create token");
        fs::set_permissions(&fixture.directory, fs::Permissions::from_mode(0o755))
            .expect("make directory permissive");
        assert_eq!(
            fixture.store.status().unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
    }

    #[cfg(unix)]
    #[test]
    fn symlink_verifier_path_is_rejected() {
        use std::os::unix::fs::symlink;
        let fixture = TestStore::new();
        let outside_target = fixture.directory.join("elsewhere.json");
        fs::write(&outside_target, b"{}\n").expect("write target file");
        enforce_file_permissions(&outside_target).expect("secure target file");
        symlink(&outside_target, &fixture.store.path).expect("create verifier symlink");
        let candidate = format!("{TOKEN_PREFIX}{}", "a".repeat(TOKEN_BYTES * 2));
        assert_eq!(
            fixture.store.verify(&candidate).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
    }

    #[cfg(unix)]
    #[test]
    fn permissive_verifier_file_is_rejected() {
        use std::os::unix::fs::PermissionsExt;
        let fixture = TestStore::new();
        fixture.store.create().expect("create token");
        fs::set_permissions(&fixture.store.path, fs::Permissions::from_mode(0o644))
            .expect("make permissions too broad");
        assert_eq!(
            fixture.store.status().unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
    }

    #[cfg(windows)]
    mod windows_tests {
        use super::super::windows_acl;
        use super::super::{HostTokenStore, TOKEN_PREFIX};
        use super::TestStore;
        use std::ffi::OsStr;
        use std::fs;
        use std::io;
        use std::mem::size_of;
        use std::os::windows::ffi::OsStrExt;
        use std::os::windows::io::FromRawHandle;
        use std::path::{Path, PathBuf};
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::{Arc, Mutex};
        use uuid::Uuid;
        use windows_sys::Win32::Foundation::{
            CloseHandle, LocalFree, HANDLE, HLOCAL, INVALID_HANDLE_VALUE,
        };
        use windows_sys::Win32::Security::Authorization::{
            ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
            GetNamedSecurityInfoW, SetNamedSecurityInfoW, SDDL_REVISION_1, SE_FILE_OBJECT,
        };
        use windows_sys::Win32::Security::{
            AclSizeInformation, GetAce, GetAclInformation, GetSecurityDescriptorControl,
            GetSecurityDescriptorDacl, GetTokenInformation, TokenUser, ACCESS_ALLOWED_ACE,
            ACE_HEADER, ACL, ACL_SIZE_INFORMATION, DACL_SECURITY_INFORMATION, INHERITED_ACE,
            PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SE_DACL_PROTECTED,
            TOKEN_QUERY, TOKEN_USER, UNPROTECTED_DACL_SECURITY_INFORMATION,
        };
        use windows_sys::Win32::Storage::FileSystem::{
            CreateFileW, FILE_ALL_ACCESS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
            FILE_READ_DATA, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
        };
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

        const SYSTEM_SID: &str = "S-1-5-18";
        const EVERYONE_SID: &str = "S-1-1-0";

        fn wide(value: &OsStr) -> Vec<u16> {
            value.encode_wide().chain(std::iter::once(0)).collect()
        }

        fn test_user_sid() -> String {
            unsafe {
                let mut token: HANDLE = std::ptr::null_mut();
                assert_ne!(
                    OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token),
                    0,
                    "OpenProcessToken failed"
                );
                let mut needed = 0u32;
                GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut needed);
                assert!(needed > 0, "GetTokenInformation size query failed");
                let mut buffer = vec![0u8; needed as usize];
                assert_ne!(
                    GetTokenInformation(
                        token,
                        TokenUser,
                        buffer.as_mut_ptr().cast(),
                        needed,
                        &mut needed,
                    ),
                    0,
                    "GetTokenInformation failed"
                );
                let token_user = &*(buffer.as_ptr() as *const TOKEN_USER);
                let mut raw: *mut u16 = std::ptr::null_mut();
                assert_ne!(
                    ConvertSidToStringSidW(token_user.User.Sid, &mut raw),
                    0,
                    "ConvertSidToStringSidW failed for current user"
                );
                let mut length = 0usize;
                while *raw.add(length) != 0 {
                    length += 1;
                }
                let sid = String::from_utf16_lossy(std::slice::from_raw_parts(raw, length));
                LocalFree(raw as HLOCAL);
                CloseHandle(token);
                sid
            }
        }

        #[derive(Debug)]
        struct AclEntry {
            ace_type: u8,
            flags: u32,
            mask: u32,
            sid: String,
        }

        #[derive(Debug)]
        struct AclSnapshot {
            protected: bool,
            entries: Vec<AclEntry>,
        }

        fn inspect_path_acl(path: &Path) -> AclSnapshot {
            let path_wide = wide(path.as_os_str());
            let mut dacl: *mut ACL = std::ptr::null_mut();
            let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
            unsafe {
                let status = GetNamedSecurityInfoW(
                    path_wide.as_ptr(),
                    SE_FILE_OBJECT,
                    DACL_SECURITY_INFORMATION,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    &mut dacl,
                    std::ptr::null_mut(),
                    &mut descriptor,
                );
                assert_eq!(status, 0, "GetNamedSecurityInfoW failed with {status}");
                let mut control: u16 = 0;
                let mut revision = 0u32;
                assert_ne!(
                    GetSecurityDescriptorControl(descriptor, &mut control, &mut revision),
                    0
                );
                assert!(!dacl.is_null(), "DACL is NULL");
                let mut info: ACL_SIZE_INFORMATION = std::mem::zeroed();
                assert_ne!(
                    GetAclInformation(
                        dacl,
                        (&mut info as *mut ACL_SIZE_INFORMATION).cast(),
                        size_of::<ACL_SIZE_INFORMATION>() as u32,
                        AclSizeInformation,
                    ),
                    0
                );
                let mut entries = Vec::new();
                for index in 0..info.AceCount {
                    let mut ace_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
                    assert_ne!(GetAce(dacl, index, &mut ace_ptr), 0);
                    let header = &*(ace_ptr as *const ACE_HEADER);
                    let (mask, sid) = if header.AceType == 0 {
                        let ace = &*(ace_ptr as *const ACCESS_ALLOWED_ACE);
                        let mut raw: *mut u16 = std::ptr::null_mut();
                        assert_ne!(
                            ConvertSidToStringSidW((&ace.SidStart as *const u32) as PSID, &mut raw),
                            0
                        );
                        let mut length = 0usize;
                        while *raw.add(length) != 0 {
                            length += 1;
                        }
                        let sid = String::from_utf16_lossy(std::slice::from_raw_parts(raw, length));
                        LocalFree(raw as HLOCAL);
                        (ace.Mask, sid)
                    } else {
                        (0, String::new())
                    };
                    entries.push(AclEntry {
                        ace_type: header.AceType,
                        flags: header.AceFlags as u32,
                        mask,
                        sid,
                    });
                }
                LocalFree(descriptor as HLOCAL);
                AclSnapshot {
                    protected: control & SE_DACL_PROTECTED != 0,
                    entries,
                }
            }
        }

        fn apply_test_acl(path: &Path, sddl: &str, protect: bool) -> io::Result<()> {
            let sddl_wide: Vec<u16> = sddl.encode_utf16().chain(std::iter::once(0)).collect();
            let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
            unsafe {
                if ConvertStringSecurityDescriptorToSecurityDescriptorW(
                    sddl_wide.as_ptr(),
                    SDDL_REVISION_1,
                    &mut descriptor,
                    std::ptr::null_mut(),
                ) == 0
                {
                    return Err(io::Error::last_os_error());
                }
            }
            let result = (|| -> io::Result<()> {
                unsafe {
                    let mut present: windows_sys::core::BOOL = 0;
                    let mut dacl: *mut ACL = std::ptr::null_mut();
                    let mut defaulted: windows_sys::core::BOOL = 0;
                    if GetSecurityDescriptorDacl(
                        descriptor,
                        &mut present,
                        &mut dacl,
                        &mut defaulted,
                    ) == 0
                    {
                        return Err(io::Error::last_os_error());
                    }
                    if present == 0 || dacl.is_null() {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidInput,
                            "test SDDL has no DACL",
                        ));
                    }
                    let path_wide = wide(path.as_os_str());
                    let security_info = DACL_SECURITY_INFORMATION
                        | if protect {
                            PROTECTED_DACL_SECURITY_INFORMATION
                        } else {
                            UNPROTECTED_DACL_SECURITY_INFORMATION
                        };
                    let status = SetNamedSecurityInfoW(
                        path_wide.as_ptr(),
                        SE_FILE_OBJECT,
                        security_info,
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                        dacl,
                        std::ptr::null(),
                    );
                    if status != 0 {
                        return Err(io::Error::from_raw_os_error(status as i32));
                    }
                }
                Ok(())
            })();
            unsafe {
                LocalFree(descriptor as HLOCAL);
            }
            result
        }

        fn assert_private_acl(snapshot: &AclSnapshot, directory: bool) {
            let user = test_user_sid();
            assert!(snapshot.protected, "DACL must be protected: {snapshot:?}");
            assert_eq!(
                snapshot.entries.len(),
                2,
                "unexpected ACE count: {snapshot:?}"
            );
            let expected_flags = if directory { 0x3 } else { 0 };
            for entry in &snapshot.entries {
                assert_eq!(entry.ace_type, 0, "unexpected ACE type: {snapshot:?}");
                assert_eq!(
                    entry.flags & INHERITED_ACE,
                    0,
                    "inherited ACE present: {snapshot:?}"
                );
                assert_eq!(
                    entry.flags, expected_flags,
                    "unexpected ACE flags: {snapshot:?}"
                );
                assert_eq!(
                    entry.mask, FILE_ALL_ACCESS,
                    "unexpected access mask: {snapshot:?}"
                );
                assert!(
                    entry.sid == user || entry.sid == SYSTEM_SID,
                    "unexpected SID: {snapshot:?}"
                );
            }
            assert!(
                snapshot.entries.iter().any(|entry| entry.sid == user),
                "missing current user ACE: {snapshot:?}"
            );
            assert!(
                snapshot.entries.iter().any(|entry| entry.sid == SYSTEM_SID),
                "missing SYSTEM ACE: {snapshot:?}"
            );
        }

        struct TempRoot {
            path: PathBuf,
        }

        impl TempRoot {
            fn new(label: &str) -> Self {
                let path = std::env::temp_dir().join(format!("sarthi-{label}-{}", Uuid::new_v4()));
                fs::create_dir_all(&path).expect("create temp root");
                Self { path }
            }

            fn path(&self) -> &Path {
                &self.path
            }
        }

        impl Drop for TempRoot {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.path);
            }
        }

        fn make_junction(link: &Path, target: &Path) {
            let status = std::process::Command::new("cmd")
                .arg("/C")
                .arg("mklink")
                .arg("/J")
                .arg(link)
                .arg(target)
                .status()
                .expect("run cmd mklink /J");
            assert!(
                status.success(),
                "mklink /J failed for {} -> {}",
                link.display(),
                target.display()
            );
        }

        fn temp_files_present(directory: &Path) -> bool {
            fs::read_dir(directory)
                .expect("read fixture directory")
                .filter_map(Result::ok)
                .any(|entry| entry.file_name().to_string_lossy().contains(".tmp"))
        }

        #[test]
        fn windows_created_directory_acl_is_protected_and_private() {
            let fixture = TestStore::new();
            assert_private_acl(&inspect_path_acl(&fixture.directory), true);
        }

        #[test]
        fn windows_created_verifier_acl_is_protected_and_private() {
            let fixture = TestStore::new();
            fixture.store.create().expect("create token");
            assert_private_acl(&inspect_path_acl(&fixture.store.path), false);
        }

        #[test]
        fn windows_current_user_has_required_access_and_token_verifies() {
            let fixture = TestStore::new();
            let token = fixture.store.create().expect("create token");
            assert!(fixture.store.verify(&token).expect("verify token"));
            let user = test_user_sid();
            let snapshot = inspect_path_acl(&fixture.store.path);
            let entry = snapshot
                .entries
                .iter()
                .find(|entry| entry.sid == user)
                .expect("current user ACE");
            assert_eq!(entry.mask, FILE_ALL_ACCESS);
            assert!(fixture.store.status().expect("status").is_some());
        }

        #[test]
        fn windows_unexpected_acl_principal_is_rejected() {
            let fixture = TestStore::new();
            let token = fixture.store.create().expect("create token");
            let user = test_user_sid();
            apply_test_acl(
                &fixture.store.path,
                &format!("D:P(A;;FA;;;SY)(A;;FA;;;{user})(A;;FR;;;{EVERYONE_SID})"),
                true,
            )
            .expect("apply broad DACL");
            let snapshot = inspect_path_acl(&fixture.store.path);
            assert!(
                snapshot
                    .entries
                    .iter()
                    .any(|entry| entry.sid == EVERYONE_SID),
                "test ACL is missing Everyone: {snapshot:?}"
            );
            assert_eq!(
                fixture.store.status().unwrap_err().kind(),
                io::ErrorKind::PermissionDenied
            );
            assert_eq!(
                fixture.store.verify(&token).unwrap_err().kind(),
                io::ErrorKind::PermissionDenied
            );
        }

        #[test]
        fn windows_permissive_inherited_acl_is_rejected() {
            let root = TempRoot::new("inherited");
            let user = test_user_sid();
            apply_test_acl(
                root.path(),
                &format!("D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;{user})(A;OICI;FR;;;{EVERYONE_SID})"),
                true,
            )
            .expect("make parent inheritable");
            let verifier_path = root.path().join("host-auth.json");
            fs::write(&verifier_path, b"{}").expect("create inherited verifier");
            let snapshot = inspect_path_acl(&verifier_path);
            assert!(
                snapshot
                    .entries
                    .iter()
                    .any(|entry| entry.sid == EVERYONE_SID && entry.flags & INHERITED_ACE != 0),
                "child must have an inherited Everyone ACE: {snapshot:?}"
            );
            let store = HostTokenStore::new(&verifier_path);
            assert_eq!(
                store.status().unwrap_err().kind(),
                io::ErrorKind::PermissionDenied
            );
        }

        #[test]
        fn windows_unprotected_dacl_is_rejected() {
            let fixture = TestStore::new();
            fixture.store.create().expect("create token");
            let user = test_user_sid();
            apply_test_acl(
                &fixture.store.path,
                &format!("D:(A;;FA;;;SY)(A;;FA;;;{user})"),
                false,
            )
            .expect("make DACL unprotected");
            let snapshot = inspect_path_acl(&fixture.store.path);
            assert!(
                !snapshot.protected,
                "DACL must be unprotected: {snapshot:?}"
            );
            assert_eq!(
                fixture.store.status().unwrap_err().kind(),
                io::ErrorKind::PermissionDenied
            );
        }

        #[test]
        fn windows_insecure_existing_verifier_is_detected() {
            let fixture = TestStore::new();
            let token = fixture.store.create().expect("create token");
            let user = test_user_sid();
            apply_test_acl(
                &fixture.store.path,
                &format!("D:P(A;;FA;;;SY)(A;;FA;;;{user})(A;;FR;;;{EVERYONE_SID})"),
                true,
            )
            .expect("make verifier permissive");
            assert_eq!(
                fixture.store.status().unwrap_err().kind(),
                io::ErrorKind::PermissionDenied
            );
            assert_eq!(
                fixture.store.verify(&token).unwrap_err().kind(),
                io::ErrorKind::PermissionDenied
            );
        }

        #[test]
        fn windows_startup_token_check_fails_closed_on_insecure_acl() {
            let fixture = TestStore::new();
            fixture.store.create().expect("create token");
            apply_test_acl(
                &fixture.store.path,
                &format!("D:(A;;FA;;;SY)(A;;FA;;;{})", test_user_sid()),
                false,
            )
            .expect("remove DACL protection");
            let error = fixture
                .store
                .status()
                .expect_err("startup token status check must fail closed");
            assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        }

        #[test]
        fn windows_directory_with_unexpected_acl_is_rejected() {
            let fixture = TestStore::new();
            fixture.store.create().expect("create token");
            let user = test_user_sid();
            apply_test_acl(
                &fixture.directory,
                &format!("D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;{user})(A;OICI;FR;;;{EVERYONE_SID})"),
                true,
            )
            .expect("make directory permissive");
            let snapshot = inspect_path_acl(&fixture.directory);
            assert!(
                snapshot
                    .entries
                    .iter()
                    .any(|entry| entry.sid == EVERYONE_SID),
                "directory test ACL is missing Everyone: {snapshot:?}"
            );
            assert_eq!(
                fixture.store.status().unwrap_err().kind(),
                io::ErrorKind::PermissionDenied
            );
        }

        #[test]
        fn windows_acl_inspection_access_denied_fails_closed() {
            let fixture = TestStore::new();
            fixture.store.create().expect("create token");
            let path_wide = wide(fixture.store.path.as_os_str());
            let handle = unsafe {
                CreateFileW(
                    path_wide.as_ptr(),
                    FILE_READ_ATTRIBUTES,
                    FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                    std::ptr::null(),
                    OPEN_EXISTING,
                    FILE_FLAG_OPEN_REPARSE_POINT,
                    std::ptr::null_mut(),
                )
            };
            assert!(
                !handle.is_null() && handle != INVALID_HANDLE_VALUE,
                "open verifier without READ_CONTROL"
            );
            let file = unsafe { std::fs::File::from_raw_handle(handle) };
            let error = windows_acl::validate_verifier_file_handle(&file).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        }

        #[test]
        fn windows_rotation_replaces_with_protected_acl_and_invalidates_old_token() {
            let fixture = TestStore::new();
            let first = fixture.store.create().expect("create first token");
            let second = fixture.store.rotate().expect("rotate token");
            assert_ne!(first, second);
            assert!(!fixture.store.verify(&first).expect("old token check"));
            assert!(fixture.store.verify(&second).expect("new token check"));
            assert_private_acl(&inspect_path_acl(&fixture.store.path), false);
            assert_private_acl(&inspect_path_acl(&fixture.directory), true);
            assert!(
                !temp_files_present(&fixture.directory),
                "temporary verifier file was left behind"
            );
        }

        #[test]
        fn windows_rotation_refuses_insecure_existing_verifier() {
            let fixture = TestStore::new();
            let token = fixture.store.create().expect("create token");
            let before = fs::read(&fixture.store.path).expect("read verifier before rotation");
            let user = test_user_sid();
            apply_test_acl(
                &fixture.store.path,
                &format!("D:P(A;;FA;;;SY)(A;;FA;;;{user})(A;;FR;;;{EVERYONE_SID})"),
                true,
            )
            .expect("make verifier permissive");
            let error = fixture.store.rotate().unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
            assert_eq!(
                fs::read(&fixture.store.path).expect("read verifier after rotation attempt"),
                before
            );
            assert!(
                !temp_files_present(&fixture.directory),
                "temporary verifier file was left behind"
            );
            assert_eq!(
                fixture.store.verify(&token).unwrap_err().kind(),
                io::ErrorKind::PermissionDenied
            );
        }

        #[test]
        fn windows_failed_replacement_keeps_old_verifier_and_cleans_temp() {
            let fixture = TestStore::new();
            let first = fixture.store.create().expect("create token");
            let path_wide = wide(fixture.store.path.as_os_str());
            let handle = unsafe {
                CreateFileW(
                    path_wide.as_ptr(),
                    FILE_READ_DATA | FILE_READ_ATTRIBUTES,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    std::ptr::null(),
                    OPEN_EXISTING,
                    FILE_FLAG_OPEN_REPARSE_POINT,
                    std::ptr::null_mut(),
                )
            };
            assert!(
                !handle.is_null() && handle != INVALID_HANDLE_VALUE,
                "hold destination verifier open"
            );
            let holder = unsafe { std::fs::File::from_raw_handle(handle) };
            assert!(
                fixture.store.rotate().is_err(),
                "rotation must fail when replacement is blocked"
            );
            drop(holder);
            assert!(
                fixture
                    .store
                    .verify(&first)
                    .expect("old token remains active"),
                "old token must remain valid after failed replacement"
            );
            assert_private_acl(&inspect_path_acl(&fixture.store.path), false);
            assert!(
                !temp_files_present(&fixture.directory),
                "temporary verifier file was left behind"
            );
        }

        #[test]
        fn windows_replacement_has_no_missing_or_insecure_window() {
            let fixture = TestStore::new();
            fixture.store.create().expect("create token");
            let reader = fixture.store.clone();
            let stop = Arc::new(AtomicBool::new(false));
            let failure = Arc::new(Mutex::new(None::<String>));
            let reader_stop = stop.clone();
            let reader_failure = failure.clone();
            let reader_thread = std::thread::spawn(move || {
                while !reader_stop.load(Ordering::Relaxed) {
                    match reader.status() {
                        Ok(Some(_)) => {}
                        Ok(None) => {
                            *reader_failure.lock().unwrap() =
                                Some("verifier disappeared during replacement".to_string());
                            break;
                        }
                        Err(error) => {
                            *reader_failure.lock().unwrap() = Some(format!(
                                "verifier ACL check failed during replacement: {error}"
                            ));
                            break;
                        }
                    }
                }
            });
            for _ in 0..40 {
                fixture.store.rotate().expect("rotate token");
            }
            stop.store(true, Ordering::Relaxed);
            reader_thread.join().expect("join reader thread");
            let message = failure.lock().unwrap().clone();
            assert!(message.is_none(), "{message:?}");
            assert!(
                !temp_files_present(&fixture.directory),
                "temporary verifier file was left behind"
            );
        }

        #[test]
        fn windows_revocation_removes_verifier_and_is_idempotent() {
            let fixture = TestStore::new();
            let token = fixture.store.create().expect("create token");
            assert!(fixture.store.revoke().expect("revoke token"));
            assert!(!fixture.store.path.exists());
            assert!(!fixture.store.verify(&token).expect("revoked token check"));
            assert!(!fixture.store.revoke().expect("second revoke"));
        }

        #[test]
        fn windows_revocation_refuses_insecure_verifier() {
            let fixture = TestStore::new();
            fixture.store.create().expect("create token");
            let user = test_user_sid();
            apply_test_acl(
                &fixture.store.path,
                &format!("D:P(A;;FA;;;SY)(A;;FA;;;{user})(A;;FR;;;{EVERYONE_SID})"),
                true,
            )
            .expect("make verifier permissive");
            assert_eq!(
                fixture.store.revoke().unwrap_err().kind(),
                io::ErrorKind::PermissionDenied
            );
            assert!(fixture.store.path.exists());
        }

        #[test]
        fn windows_reparse_points_are_rejected() {
            let root = TempRoot::new("reparse");
            let real_dir = root.path().join("real");
            fs::create_dir_all(&real_dir).expect("create real directory");
            let real_store = HostTokenStore::new(real_dir.join("host-auth.json"));
            real_store.create().expect("create token in real directory");
            let candidate = format!("{TOKEN_PREFIX}{}", "a".repeat(64));

            let junction_parent = root.path().join("linked-parent");
            make_junction(&junction_parent, &real_dir);
            let linked_store = HostTokenStore::new(junction_parent.join("host-auth.json"));
            assert_eq!(
                linked_store.status().unwrap_err().kind(),
                io::ErrorKind::InvalidData
            );
            assert_eq!(
                linked_store.verify(&candidate).unwrap_err().kind(),
                io::ErrorKind::InvalidData
            );
            fs::remove_dir(&junction_parent).expect("remove parent junction");
            assert!(
                real_dir.join("host-auth.json").exists(),
                "junction cleanup must not remove the target"
            );

            let target_dir = root.path().join("target-dir");
            fs::create_dir_all(&target_dir).expect("create target directory");
            let junction_verifier = root.path().join("linked-verifier");
            make_junction(&junction_verifier, &target_dir);
            let verifier_store = HostTokenStore::new(&junction_verifier);
            assert_eq!(
                verifier_store.status().unwrap_err().kind(),
                io::ErrorKind::InvalidData
            );
            fs::remove_dir(&junction_verifier).expect("remove verifier junction");

            let fixture = TestStore::new();
            fixture.store.create().expect("create token for symlink");
            let target = fixture.directory.join("target-auth.json");
            fs::rename(&fixture.store.path, &target).expect("move verifier target");
            if std::os::windows::fs::symlink_file(&target, &fixture.store.path).is_ok() {
                assert_eq!(
                    fixture.store.status().unwrap_err().kind(),
                    io::ErrorKind::InvalidData
                );
                assert_eq!(
                    fixture.store.verify(&candidate).unwrap_err().kind(),
                    io::ErrorKind::InvalidData
                );
                fs::remove_file(&fixture.store.path).expect("remove verifier symlink");
            }
        }
    }
}

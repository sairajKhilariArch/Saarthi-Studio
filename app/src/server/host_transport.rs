//! Opt-in HTTPS listener configuration for the restricted desktop host API.
//!
//! This module deliberately fails closed: the listener is disabled unless explicitly
//! enabled, the bind address must be a specific local/private address, and TLS files
//! must be supplied. There is no plaintext HTTP fallback.

use axum_server::tls_rustls::RustlsConfig;
#[cfg(unix)]
use std::fs;
use std::{
    env,
    error::Error,
    io,
    net::{IpAddr, SocketAddr},
    path::{Path, PathBuf},
};

const DEFAULT_PORT: u16 = 8766;

#[derive(Clone, Debug)]
pub(crate) struct RemoteListenerConfig {
    bind_ip: IpAddr,
    port: u16,
    certificate_path: PathBuf,
    private_key_path: PathBuf,
}

impl RemoteListenerConfig {
    /// Read opt-in listener settings. Missing ENABLED means disabled.
    pub(crate) fn from_env() -> Result<Option<Self>, Box<dyn Error>> {
        let enabled = match env::var("FREE_AI_STUDIO_HOST_API_ENABLED") {
            Ok(value) => parse_enabled(&value)?,
            Err(env::VarError::NotPresent) => false,
            Err(error) => return Err(Box::new(error)),
        };
        if !enabled {
            return Ok(None);
        }

        let bind_text = env::var("FREE_AI_STUDIO_HOST_API_BIND").map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "Host API is enabled, but FREE_AI_STUDIO_HOST_API_BIND is not set.",
            )
        })?;
        let bind_ip = parse_bind_ip(&bind_text)?;

        let port = match env::var("FREE_AI_STUDIO_HOST_API_PORT") {
            Ok(value) => {
                let value: u16 = value.parse().map_err(|_| {
                    io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "Host API port must be an integer from 1 to 65535.",
                    )
                })?;
                if value == 0 {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "Host API port 0 is not allowed.",
                    )
                    .into());
                }
                value
            }
            Err(env::VarError::NotPresent) => DEFAULT_PORT,
            Err(error) => return Err(Box::new(error)),
        };

        let certificate_path = required_path("FREE_AI_STUDIO_HOST_API_TLS_CERT")?;
        let private_key_path = required_path("FREE_AI_STUDIO_HOST_API_TLS_KEY")?;
        validate_regular_file(&certificate_path, false)?;
        validate_regular_file(&private_key_path, true)?;

        Ok(Some(Self {
            bind_ip,
            port,
            certificate_path,
            private_key_path,
        }))
    }

    pub(crate) fn socket_addr(&self) -> SocketAddr {
        SocketAddr::new(self.bind_ip, self.port)
    }

    pub(crate) async fn load_tls_config(&self) -> Result<RustlsConfig, Box<dyn Error>> {
        #[cfg(windows)]
        {
            // Validate and read both files through opened handles. Passing the exact
            // validated bytes to rustls closes the path-swap window between the ACL
            // check and TLS parsing. Rustls still fails startup on malformed PEM,
            // missing certificates, or a key that does not match the certificate.
            // Client-side certificate verification is still required; the server
            // never asks Android to bypass it.
            let certificate = windows_tls::read_validated_certificate(&self.certificate_path)?;
            let private_key = windows_tls::read_validated_private_key(&self.private_key_path)?;
            Ok(RustlsConfig::from_pem(certificate, private_key).await?)
        }
        #[cfg(unix)]
        {
            // Rustls fails startup on malformed PEM, missing certificates, or a key that
            // does not match the certificate. Client-side certificate verification is
            // still required; the server never asks Android to bypass it.
            Ok(RustlsConfig::from_pem_file(&self.certificate_path, &self.private_key_path).await?)
        }
        #[cfg(not(any(unix, windows)))]
        {
            Err(disabled_platform_error().into())
        }
    }
}

fn required_path(name: &str) -> Result<PathBuf, Box<dyn Error>> {
    let raw = env::var(name).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("Host API is enabled, but {name} is not set."),
        )
    })?;
    if raw.trim().is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{name} must not be empty."),
        )
        .into());
    }
    Ok(PathBuf::from(raw))
}

fn parse_enabled(raw: &str) -> Result<bool, io::Error> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "true" => Ok(true),
        "false" => Ok(false),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "FREE_AI_STUDIO_HOST_API_ENABLED must be exactly true or false.",
        )),
    }
}

fn parse_bind_ip(raw: &str) -> Result<IpAddr, io::Error> {
    let ip: IpAddr = raw.trim().parse().map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "Host API bind must be a literal IP address, not a hostname.",
        )
    })?;
    if !is_approved_bind_ip(ip) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Host API may bind only to loopback, private, link-local, or shared VPN-range IPs. Unspecified/public addresses are refused.",
        ));
    }
    Ok(ip)
}

fn is_approved_bind_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(value) => {
            let octets = value.octets();
            value.is_loopback()
                || value.is_private()
                || (octets[0] == 169 && octets[1] == 254) // link-local 169.254.0.0/16
                || (octets[0] == 100 && (64..=127).contains(&octets[1])) // shared 100.64.0.0/10, often used by VPNs
        }
        IpAddr::V6(value) => {
            let first = value.segments()[0];
            value.is_loopback()
                || first & 0xfe00 == 0xfc00 // unique-local fc00::/7
                || first & 0xffc0 == 0xfe80 // link-local fe80::/10
        }
    }
}

fn validate_regular_file(path: &Path, private_key: bool) -> Result<(), Box<dyn Error>> {
    #[cfg(windows)]
    {
        if private_key {
            windows_tls::validate_private_key_file(path)?;
        } else {
            windows_tls::validate_certificate_file(path)?;
        }
        Ok(())
    }
    #[cfg(unix)]
    {
        let metadata = fs::symlink_metadata(path)?;
        if metadata.file_type().is_symlink() || !metadata.is_file() || metadata.len() == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "TLS {} must be a non-empty regular file, not a symlink: {}",
                    if private_key {
                        "private key"
                    } else {
                        "certificate"
                    },
                    path.display()
                ),
            )
            .into());
        }

        if private_key {
            use std::os::unix::fs::PermissionsExt;
            let mode = metadata.permissions().mode() & 0o777;
            if mode & 0o077 != 0 {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    format!("TLS private key permissions are too broad (mode {mode:o}); run chmod 600 {}.", path.display()),
                ).into());
            }
        }
        Ok(())
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (path, private_key);
        Err(disabled_platform_error().into())
    }
}

#[cfg(not(any(unix, windows)))]
fn disabled_platform_error() -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        "Remote host API is disabled on this platform until TLS private-key ACL validation is implemented.",
    )
}

#[cfg(windows)]
mod windows_tls {
    use std::{
        ffi::{c_void, OsStr},
        fs::{self, File},
        io::{self, Read},
        mem::size_of,
        os::windows::ffi::OsStrExt,
        os::windows::fs::MetadataExt,
        os::windows::io::{AsRawHandle, FromRawHandle},
        path::Path,
        ptr,
    };
    use windows_sys::Win32::Foundation::{
        CloseHandle, LocalFree, HANDLE, HLOCAL, INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::Security::Authorization::{
        ConvertSidToStringSidW, GetSecurityInfo, SE_FILE_OBJECT,
    };
    use windows_sys::Win32::Security::{
        AclSizeInformation, GetAce, GetAclInformation, GetSecurityDescriptorControl,
        GetTokenInformation, IsValidSecurityDescriptor, TokenUser, ACCESS_ALLOWED_ACE, ACE_HEADER,
        ACL, ACL_SIZE_INFORMATION, DACL_SECURITY_INFORMATION, INHERITED_ACE,
        OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SE_DACL_PROTECTED, TOKEN_QUERY,
        TOKEN_USER,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_READ, FILE_READ_ATTRIBUTES, FILE_READ_DATA,
        FILE_SHARE_DELETE, FILE_SHARE_READ, OPEN_EXISTING, READ_CONTROL,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    const ACCESS_ALLOWED_ACE_TYPE: u8 = 0;
    const SYSTEM_SID: &str = "S-1-5-18";
    const ADMINISTRATORS_SID: &str = "S-1-5-32-544";
    // The private key may grant read access only. FILE_GENERIC_READ includes
    // FILE_READ_DATA, FILE_READ_ATTRIBUTES, FILE_READ_EA, READ_CONTROL and SYNCHRONIZE.
    const TLS_PRIVATE_KEY_ALLOWED_MASK: u32 = FILE_GENERIC_READ;
    // These are the minimum rights required to open, inspect and read the key.
    const TLS_PRIVATE_KEY_REQUIRED_MASK: u32 = FILE_READ_DATA | READ_CONTROL | FILE_READ_ATTRIBUTES;

    fn invalid_input(message: impl Into<String>) -> io::Error {
        io::Error::new(io::ErrorKind::InvalidInput, message.into())
    }

    fn wide(value: &OsStr) -> Vec<u16> {
        value.encode_wide().chain(std::iter::once(0)).collect()
    }

    fn is_reparse_point(metadata: &fs::Metadata) -> bool {
        metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
            || metadata.file_type().is_symlink()
    }

    fn sid_to_string(sid: PSID) -> io::Result<String> {
        if sid.is_null() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "TLS security identifier is missing",
            ));
        }
        unsafe {
            let mut raw: *mut u16 = ptr::null_mut();
            if ConvertSidToStringSidW(sid, &mut raw) == 0 {
                return Err(io::Error::last_os_error());
            }
            if raw.is_null() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "TLS security identifier could not be formatted",
                ));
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

    fn current_user_sid_string() -> io::Result<String> {
        unsafe {
            let mut token: HANDLE = ptr::null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                return Err(io::Error::last_os_error());
            }
            let result = (|| -> io::Result<String> {
                let mut needed = 0u32;
                GetTokenInformation(token, TokenUser, ptr::null_mut(), 0, &mut needed);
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

    struct AceEntry {
        ace_type: u8,
        flags: u32,
        mask: u32,
        sid: String,
    }

    struct DaclSummary {
        owner_sid: String,
        protected: bool,
        entries: Vec<AceEntry>,
    }

    fn read_handle_dacl(handle: HANDLE) -> io::Result<DaclSummary> {
        let mut owner_sid = ptr::null_mut();
        let mut dacl: *mut ACL = ptr::null_mut();
        let mut descriptor: PSECURITY_DESCRIPTOR = ptr::null_mut();
        let status = unsafe {
            GetSecurityInfo(
                handle,
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION | OWNER_SECURITY_INFORMATION,
                &mut owner_sid,
                ptr::null_mut(),
                &mut dacl,
                ptr::null_mut(),
                &mut descriptor,
            )
        };
        if status != 0 {
            return Err(io::Error::from_raw_os_error(status as i32));
        }
        let owned = OwnedSecurityDescriptor(descriptor);
        unsafe {
            if owned.0.is_null() || IsValidSecurityDescriptor(owned.0) == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "TLS private key security descriptor is invalid",
                ));
            }
            let mut control: u16 = 0;
            let mut revision = 0u32;
            if GetSecurityDescriptorControl(owned.0, &mut control, &mut revision) == 0 {
                return Err(io::Error::last_os_error());
            }
            if dacl.is_null() {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "TLS private key ACL is missing or NULL",
                ));
            }
            if owner_sid.is_null() {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "TLS private key owner is missing",
                ));
            }
            let owner = sid_to_string(owner_sid)?;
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
                let mut ace_ptr: *mut c_void = ptr::null_mut();
                if GetAce(dacl, index, &mut ace_ptr) == 0 {
                    return Err(io::Error::last_os_error());
                }
                if ace_ptr.is_null() {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "TLS private key ACL contains an invalid ACE",
                    ));
                }
                let header = &*(ace_ptr as *const ACE_HEADER);
                if (header.AceSize as usize) < size_of::<ACE_HEADER>() {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "TLS private key ACL contains a malformed ACE",
                    ));
                }
                if header.AceType == ACCESS_ALLOWED_ACE_TYPE {
                    if (header.AceSize as usize) < size_of::<ACCESS_ALLOWED_ACE>() {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "TLS private key ACL contains a malformed ACE",
                        ));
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
            Ok(DaclSummary {
                owner_sid: owner,
                protected: control & SE_DACL_PROTECTED != 0,
                entries,
            })
        }
    }

    pub(super) fn validate_private_key_handle(file: &File) -> io::Result<()> {
        let summary = read_handle_dacl(file.as_raw_handle())?;
        let user_sid = current_user_sid_string()?;
        // Windows grants the owner implicit READ_CONTROL and WRITE_DAC. An owner
        // outside the current user and trusted OS administrator identities could
        // rewrite the DACL, so reject that ownership instead of repairing it.
        if summary.owner_sid != user_sid
            && summary.owner_sid != SYSTEM_SID
            && summary.owner_sid != ADMINISTRATORS_SID
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "TLS private key owner is an unexpected identity",
            ));
        }
        if !summary.protected {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "TLS private key permissions are too broad: the DACL is not protected from inheritance",
            ));
        }
        let mut saw_user = false;
        let mut user_mask = 0u32;
        for entry in &summary.entries {
            if entry.ace_type != ACCESS_ALLOWED_ACE_TYPE || entry.flags & INHERITED_ACE != 0 {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "TLS private key ACL contains an unexpected ACE",
                ));
            }
            if entry.sid != user_sid {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "TLS private key ACL grants access to an unexpected identity",
                ));
            }
            if entry.mask & !TLS_PRIVATE_KEY_ALLOWED_MASK != 0 {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "TLS private key ACL grants excessive access rights",
                ));
            }
            saw_user = true;
            user_mask |= entry.mask;
        }
        if !saw_user {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "TLS private key ACL is missing the required current-user access",
            ));
        }
        if user_mask & TLS_PRIVATE_KEY_REQUIRED_MASK != TLS_PRIVATE_KEY_REQUIRED_MASK {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "TLS private key ACL does not grant the required read access to the current user",
            ));
        }
        Ok(())
    }

    fn open_file_handle(path: &Path, access: u32) -> io::Result<File> {
        let path_wide = wide(path.as_os_str());
        unsafe {
            let handle = CreateFileW(
                path_wide.as_ptr(),
                access,
                FILE_SHARE_READ | FILE_SHARE_DELETE,
                ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_OPEN_REPARSE_POINT,
                ptr::null_mut(),
            );
            if handle.is_null() || handle == INVALID_HANDLE_VALUE {
                return Err(io::Error::last_os_error());
            }
            Ok(File::from_raw_handle(handle))
        }
    }

    fn open_parent_directory(path: &Path) -> io::Result<File> {
        let parent = path
            .parent()
            .filter(|value| !value.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let parent_wide = wide(parent.as_os_str());
        unsafe {
            let handle = CreateFileW(
                parent_wide.as_ptr(),
                FILE_READ_ATTRIBUTES | READ_CONTROL,
                FILE_SHARE_READ | FILE_SHARE_DELETE,
                ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
                ptr::null_mut(),
            );
            if handle.is_null() || handle == INVALID_HANDLE_VALUE {
                return Err(io::Error::last_os_error());
            }
            Ok(File::from_raw_handle(handle))
        }
    }

    fn open_regular_file(path: &Path, label: &str, access: u32) -> io::Result<File> {
        let file = open_file_handle(path, access)?;
        let metadata = file.metadata()?;
        if is_reparse_point(&metadata) || !metadata.is_file() {
            return Err(invalid_input(format!(
                "{label} must be a regular, non-symlink file: {}",
                path.display()
            )));
        }
        if metadata.len() == 0 {
            return Err(invalid_input(format!(
                "{label} must be a non-empty regular file: {}",
                path.display()
            )));
        }
        let parent = open_parent_directory(path)?;
        let parent_metadata = parent.metadata()?;
        if is_reparse_point(&parent_metadata) || !parent_metadata.is_dir() {
            return Err(invalid_input(format!(
                "{label} parent directory must not be a symlink or junction: {}",
                path.display()
            )));
        }
        Ok(file)
    }

    fn read_file_bytes(mut file: File, path: &Path, label: &str) -> io::Result<Vec<u8>> {
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        if bytes.is_empty() {
            return Err(invalid_input(format!(
                "{label} must be a non-empty regular file: {}",
                path.display()
            )));
        }
        Ok(bytes)
    }

    pub(super) fn validate_certificate_file(path: &Path) -> io::Result<()> {
        let _file = open_regular_file(
            path,
            "TLS certificate",
            FILE_READ_DATA | FILE_READ_ATTRIBUTES,
        )?;
        Ok(())
    }

    pub(super) fn read_validated_certificate(path: &Path) -> io::Result<Vec<u8>> {
        let file = open_regular_file(
            path,
            "TLS certificate",
            FILE_READ_DATA | FILE_READ_ATTRIBUTES,
        )?;
        read_file_bytes(file, path, "TLS certificate")
    }

    pub(super) fn validate_private_key_file(path: &Path) -> io::Result<()> {
        let file = open_regular_file(
            path,
            "TLS private key",
            FILE_READ_DATA | FILE_READ_ATTRIBUTES | READ_CONTROL,
        )?;
        validate_private_key_handle(&file)
    }

    pub(super) fn read_validated_private_key(path: &Path) -> io::Result<Vec<u8>> {
        let file = open_regular_file(
            path,
            "TLS private key",
            FILE_READ_DATA | FILE_READ_ATTRIBUTES | READ_CONTROL,
        )?;
        validate_private_key_handle(&file)?;
        read_file_bytes(file, path, "TLS private key")
    }
}

#[cfg(test)]
mod tests {
    use super::{is_approved_bind_ip, parse_bind_ip, parse_enabled};
    use std::net::IpAddr;
    use std::str::FromStr;

    #[test]
    fn listener_is_opt_in_and_flag_is_strict() {
        assert!(!parse_enabled("false").unwrap());
        assert!(!parse_enabled(" FALSE ").unwrap());
        assert!(parse_enabled("true").unwrap());
        assert!(parse_enabled("yes").is_err());
        assert!(parse_enabled("1").is_err());
    }

    #[test]
    fn bind_policy_rejects_unspecified_and_public_addresses() {
        for value in ["0.0.0.0", "::", "8.8.8.8", "2001:4860:4860::8888"] {
            assert!(parse_bind_ip(value).is_err(), "should reject {value}");
        }
    }

    #[test]
    fn bind_policy_accepts_loopback_private_link_local_and_shared_vpn_range() {
        for value in [
            "127.0.0.1",
            "192.168.1.8",
            "10.8.0.4",
            "169.254.10.2",
            "100.100.2.3",
            "::1",
            "fd12:3456::2",
            "fe80::1234",
        ] {
            assert!(parse_bind_ip(value).is_ok(), "should accept {value}");
        }
    }

    #[test]
    fn hostnames_are_not_accepted_as_bind_addresses() {
        assert!(parse_bind_ip("my-desktop.local").is_err());
    }

    #[test]
    fn address_policy_never_accepts_multicast_or_unspecified() {
        for value in ["224.0.0.1", "ff02::1"] {
            let ip = IpAddr::from_str(value).unwrap();
            assert!(!is_approved_bind_ip(ip));
        }
    }
}

#[cfg(all(test, windows))]
mod windows_tls_tests {
    use super::{windows_tls, RemoteListenerConfig};
    use std::{
        ffi::c_void,
        fs, io,
        mem::size_of,
        net::IpAddr,
        os::windows::ffi::OsStrExt,
        os::windows::io::FromRawHandle,
        path::{Path, PathBuf},
        ptr,
    };
    use windows_sys::core::BOOL;
    use windows_sys::Win32::Foundation::{
        CloseHandle, LocalFree, HANDLE, HLOCAL, INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::Security::Authorization::{
        ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
        GetNamedSecurityInfoW, SetNamedSecurityInfoW, SDDL_REVISION_1, SE_FILE_OBJECT,
    };
    use windows_sys::Win32::Security::{
        AclSizeInformation, GetAce, GetAclInformation, GetSecurityDescriptorControl,
        GetSecurityDescriptorDacl, GetTokenInformation, IsValidSecurityDescriptor, TokenUser,
        ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, ACL_SIZE_INFORMATION, DACL_SECURITY_INFORMATION,
        INHERITED_ACE, PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
        SE_DACL_PROTECTED, TOKEN_QUERY, TOKEN_USER, UNPROTECTED_DACL_SECURITY_INFORMATION,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_READ, FILE_READ_ATTRIBUTES,
        FILE_READ_DATA, FILE_SHARE_DELETE, FILE_SHARE_READ, OPEN_EXISTING, READ_CONTROL,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    const SYSTEM_SID: &str = "S-1-5-18";
    const EVERYONE_SID: &str = "S-1-1-0";
    const USERS_SID: &str = "S-1-5-32-545";
    const ADMINISTRATORS_SID: &str = "S-1-5-32-544";
    const ACCESS_ALLOWED_ACE_TYPE: u8 = 0;
    const TLS_PRIVATE_KEY_REQUIRED_MASK: u32 = FILE_READ_DATA | READ_CONTROL | FILE_READ_ATTRIBUTES;

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("sarthi-tls-{label}-{}", uuid::Uuid::new_v4()));
            fs::create_dir_all(&path).expect("create temp directory");
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn wide(value: &std::ffi::OsStr) -> Vec<u16> {
        value.encode_wide().chain(std::iter::once(0)).collect()
    }

    fn test_user_sid() -> String {
        unsafe {
            let mut token: HANDLE = ptr::null_mut();
            assert_ne!(
                OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token),
                0,
                "open process token"
            );
            let mut needed = 0u32;
            GetTokenInformation(token, TokenUser, ptr::null_mut(), 0, &mut needed);
            assert_ne!(needed, 0, "query token user size");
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
                "query token user"
            );
            CloseHandle(token);
            let token_user = &*(buffer.as_ptr() as *const TOKEN_USER);
            let mut raw: *mut u16 = ptr::null_mut();
            assert_ne!(
                ConvertSidToStringSidW(token_user.User.Sid, &mut raw),
                0,
                "format user SID"
            );
            let mut length = 0usize;
            while *raw.add(length) != 0 {
                length += 1;
            }
            let sid = String::from_utf16_lossy(std::slice::from_raw_parts(raw, length));
            LocalFree(raw as HLOCAL);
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
        let mut descriptor: PSECURITY_DESCRIPTOR = ptr::null_mut();
        let mut dacl: *mut ACL = ptr::null_mut();
        let status = unsafe {
            GetNamedSecurityInfoW(
                path_wide.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                ptr::null_mut(),
                ptr::null_mut(),
                &mut dacl,
                ptr::null_mut(),
                &mut descriptor,
            )
        };
        assert_eq!(
            status,
            0,
            "GetNamedSecurityInfoW failed for {}",
            path.display()
        );
        unsafe {
            assert!(!descriptor.is_null(), "security descriptor is NULL");
            assert_ne!(
                IsValidSecurityDescriptor(descriptor),
                0,
                "security descriptor is invalid"
            );
            let mut control: u16 = 0;
            let mut revision = 0u32;
            assert_ne!(
                GetSecurityDescriptorControl(descriptor, &mut control, &mut revision),
                0,
                "read security descriptor control"
            );
            let mut entries = Vec::new();
            if !dacl.is_null() {
                let mut info: ACL_SIZE_INFORMATION = std::mem::zeroed();
                assert_ne!(
                    GetAclInformation(
                        dacl,
                        (&mut info as *mut ACL_SIZE_INFORMATION).cast(),
                        size_of::<ACL_SIZE_INFORMATION>() as u32,
                        AclSizeInformation,
                    ),
                    0,
                    "read ACL information"
                );
                for index in 0..info.AceCount {
                    let mut ace_ptr: *mut c_void = ptr::null_mut();
                    assert_ne!(GetAce(dacl, index, &mut ace_ptr), 0, "read ACE");
                    assert!(!ace_ptr.is_null(), "ACE pointer is NULL");
                    let header = &*(ace_ptr as *const ACE_HEADER);
                    let (mask, sid) = if header.AceType == ACCESS_ALLOWED_ACE_TYPE {
                        let ace = &*(ace_ptr as *const ACCESS_ALLOWED_ACE);
                        let mut raw: *mut u16 = ptr::null_mut();
                        assert_ne!(
                            ConvertSidToStringSidW((&ace.SidStart as *const u32) as PSID, &mut raw),
                            0,
                            "format ACE SID"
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
        let mut descriptor: PSECURITY_DESCRIPTOR = ptr::null_mut();
        unsafe {
            if ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl_wide.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                ptr::null_mut(),
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
        }
        let result = (|| -> io::Result<()> {
            unsafe {
                let mut present: BOOL = 0;
                let mut dacl: *mut ACL = ptr::null_mut();
                let mut defaulted: BOOL = 0;
                if GetSecurityDescriptorDacl(descriptor, &mut present, &mut dacl, &mut defaulted)
                    == 0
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
                    ptr::null_mut(),
                    ptr::null_mut(),
                    dacl,
                    ptr::null(),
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

    fn set_null_dacl(path: &Path) {
        let path_wide = wide(path.as_os_str());
        let status = unsafe {
            SetNamedSecurityInfoW(
                path_wide.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null(),
            )
        };
        assert_eq!(status, 0, "set NULL DACL");
    }

    fn apply_secure_key_acl(path: &Path) {
        let user = test_user_sid();
        apply_test_acl(path, &format!("D:P(A;;GR;;;{user})"), true)
            .expect("apply secure private-key DACL");
        let snapshot = inspect_path_acl(path);
        assert!(snapshot.protected, "secure key DACL must be protected");
        assert_eq!(
            snapshot.entries.len(),
            1,
            "secure key DACL must have one ACE: {snapshot:?}",
        );
        let entry = &snapshot.entries[0];
        assert_eq!(entry.ace_type, ACCESS_ALLOWED_ACE_TYPE);
        assert_eq!(entry.flags & INHERITED_ACE, 0);
        assert_eq!(entry.sid, user);
        assert_eq!(
            entry.mask & !FILE_GENERIC_READ,
            0,
            "secure key ACE must not grant write/delete/extra rights"
        );
    }

    fn write_tls_fixture(dir: &Path, label: &str) -> (PathBuf, PathBuf, String) {
        let generated = rcgen::generate_simple_self_signed(vec!["127.0.0.1".to_string()])
            .expect("generate self-signed test certificate");
        let certificate = generated.cert.pem();
        let private_key = generated.key_pair.serialize_pem();
        let certificate_path = dir.join(format!("{label}-cert.pem"));
        let private_key_path = dir.join(format!("{label}-key.pem"));
        fs::write(&certificate_path, certificate.as_bytes()).expect("write test certificate");
        fs::write(&private_key_path, private_key.as_bytes()).expect("write test private key");
        (certificate_path, private_key_path, private_key)
    }

    fn write_dummy_key(dir: &Path, name: &str) -> PathBuf {
        let path = dir.join(name);
        fs::write(&path, b"test-only dummy key content").expect("write dummy key");
        path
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

    fn test_config(certificate_path: PathBuf, private_key_path: PathBuf) -> RemoteListenerConfig {
        RemoteListenerConfig {
            bind_ip: IpAddr::from([127, 0, 0, 1]),
            port: 8766,
            certificate_path,
            private_key_path,
        }
    }

    fn error_kind(error: &(dyn std::error::Error + 'static)) -> Option<io::ErrorKind> {
        error.downcast_ref::<io::Error>().map(io::Error::kind)
    }

    fn ensure_crypto_provider() {
        let _ = rustls::crypto::ring::default_provider().install_default();
    }

    #[test]
    fn windows_tls_secure_key_acl_is_validated_and_read() {
        let dir = TempDir::new("secure");
        let (certificate_path, private_key_path, private_key) =
            write_tls_fixture(dir.path(), "secure");
        apply_secure_key_acl(&private_key_path);

        let snapshot = inspect_path_acl(&private_key_path);
        assert!(snapshot.protected);
        assert_eq!(snapshot.entries.len(), 1);
        assert!(snapshot
            .entries
            .iter()
            .all(|entry| entry.flags & INHERITED_ACE == 0));

        windows_tls::validate_certificate_file(&certificate_path)
            .expect("public certificate must validate");
        windows_tls::validate_private_key_file(&private_key_path)
            .expect("secure private key must validate");
        let bytes = windows_tls::read_validated_private_key(&private_key_path)
            .expect("secure private key must be readable");
        assert_eq!(bytes, private_key.as_bytes());
    }

    #[test]
    fn windows_tls_current_user_has_required_access() {
        let dir = TempDir::new("required-access");
        let (_, private_key_path, _) = write_tls_fixture(dir.path(), "required");
        apply_secure_key_acl(&private_key_path);
        let user = test_user_sid();
        let snapshot = inspect_path_acl(&private_key_path);
        let entry = snapshot
            .entries
            .iter()
            .find(|entry| entry.sid == user)
            .expect("current user ACE");
        assert_eq!(
            entry.mask & TLS_PRIVATE_KEY_REQUIRED_MASK,
            TLS_PRIVATE_KEY_REQUIRED_MASK,
            "current user ACE must grant required read access: {snapshot:?}"
        );
        assert!(
            windows_tls::read_validated_private_key(&private_key_path).is_ok(),
            "current user must be able to read the key"
        );
    }

    #[test]
    fn windows_tls_unexpected_principal_ace_is_rejected() {
        let user = test_user_sid();
        for (label, extra_sid) in [
            ("everyone", EVERYONE_SID),
            ("users", USERS_SID),
            ("administrators", ADMINISTRATORS_SID),
            ("system", SYSTEM_SID),
        ] {
            let dir = TempDir::new(label);
            let private_key_path = write_dummy_key(dir.path(), "key.pem");
            apply_test_acl(
                &private_key_path,
                &format!("D:P(A;;GR;;;{user})(A;;FR;;;{extra_sid})"),
                true,
            )
            .expect("apply broad DACL");
            let snapshot = inspect_path_acl(&private_key_path);
            assert!(
                snapshot.entries.iter().any(|entry| entry.sid == extra_sid),
                "{label} ACE must exist in test fixture: {snapshot:?}"
            );
            let error = windows_tls::validate_private_key_file(&private_key_path)
                .expect_err("unexpected principal must be rejected");
            assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        }
    }

    #[test]
    fn windows_tls_permissive_inherited_acl_is_rejected() {
        let dir = TempDir::new("inherited");
        let user = test_user_sid();
        apply_test_acl(
            dir.path(),
            &format!("D:P(A;OICI;FA;;;{user})(A;OICI;FR;;;{EVERYONE_SID})"),
            true,
        )
        .expect("make parent directory inheritable and permissive");
        let private_key_path = write_dummy_key(dir.path(), "key.pem");
        let snapshot = inspect_path_acl(&private_key_path);
        assert!(
            snapshot
                .entries
                .iter()
                .any(|entry| { entry.sid == EVERYONE_SID && entry.flags & INHERITED_ACE != 0 }),
            "key must inherit Everyone ACE: {snapshot:?}"
        );
        let error = windows_tls::validate_private_key_file(&private_key_path)
            .expect_err("permissive inherited ACL must be rejected");
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
    }

    #[test]
    fn windows_tls_unprotected_dacl_is_rejected() {
        let dir = TempDir::new("unprotected");
        let private_key_path = write_dummy_key(dir.path(), "key.pem");
        let user = test_user_sid();
        apply_test_acl(&private_key_path, &format!("D:(A;;GR;;;{user})"), false)
            .expect("make private-key DACL unprotected");
        let snapshot = inspect_path_acl(&private_key_path);
        assert!(
            !snapshot.protected,
            "DACL must be unprotected: {snapshot:?}"
        );
        let error = windows_tls::validate_private_key_file(&private_key_path)
            .expect_err("unprotected DACL must be rejected");
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
    }

    #[test]
    fn windows_tls_null_or_empty_dacl_is_rejected() {
        let dir = TempDir::new("null-dacl");
        let private_key_path = write_dummy_key(dir.path(), "null-key.pem");
        set_null_dacl(&private_key_path);
        let error = windows_tls::validate_private_key_file(&private_key_path)
            .expect_err("NULL DACL must be rejected");
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert!(
            error.to_string().contains("missing or NULL"),
            "unexpected NULL DACL error: {error}"
        );

        let empty_key_path = write_dummy_key(dir.path(), "empty-key.pem");
        apply_test_acl(&empty_key_path, "D:P", true).expect("apply empty protected DACL");
        let snapshot = inspect_path_acl(&empty_key_path);
        assert!(snapshot.protected, "empty test DACL must be protected");
        assert!(snapshot.entries.is_empty(), "empty test DACL has ACEs");
        let error = windows_tls::validate_private_key_file(&empty_key_path)
            .expect_err("empty DACL must be rejected");
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
    }

    #[test]
    fn windows_tls_insecure_existing_key_is_rejected_without_repair() {
        let dir = TempDir::new("insecure");
        let (certificate_path, private_key_path, private_key) =
            write_tls_fixture(dir.path(), "insecure");
        let user = test_user_sid();
        apply_test_acl(&private_key_path, &format!("D:P(A;;FA;;;{user})"), true)
            .expect("make key ACL excessive");
        let before = inspect_path_acl(&private_key_path);
        let error = windows_tls::validate_private_key_file(&private_key_path)
            .expect_err("excessive key ACL must be rejected");
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert!(
            error.to_string().contains("excessive access rights"),
            "unexpected excessive ACL error: {error}"
        );
        let after = inspect_path_acl(&private_key_path);
        assert_eq!(before.protected, after.protected);
        assert_eq!(
            before
                .entries
                .iter()
                .map(|entry| (entry.ace_type, entry.flags, entry.mask, entry.sid.clone()))
                .collect::<Vec<_>>(),
            after
                .entries
                .iter()
                .map(|entry| (entry.ace_type, entry.flags, entry.mask, entry.sid.clone()))
                .collect::<Vec<_>>(),
            "validation must not repair or change the existing key ACL"
        );
        let config = test_config(certificate_path, private_key_path);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("build runtime");
        let error = runtime
            .block_on(config.load_tls_config())
            .expect_err("TLS config load must fail closed");
        assert_eq!(
            error_kind(error.as_ref()),
            Some(io::ErrorKind::PermissionDenied)
        );
        let message = error.to_string();
        assert!(
            !message.contains("BEGIN PRIVATE KEY") && !message.contains(&private_key),
            "TLS error must not expose private-key contents"
        );
    }

    #[test]
    fn windows_tls_acl_inspection_access_denied_fails_closed() {
        let dir = TempDir::new("acl-denied");
        let private_key_path = write_dummy_key(dir.path(), "key.pem");
        apply_secure_key_acl(&private_key_path);
        let path_wide = wide(private_key_path.as_os_str());
        let handle = unsafe {
            CreateFileW(
                path_wide.as_ptr(),
                FILE_READ_ATTRIBUTES,
                FILE_SHARE_READ | FILE_SHARE_DELETE,
                ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_OPEN_REPARSE_POINT,
                ptr::null_mut(),
            )
        };
        assert!(
            !handle.is_null() && handle != INVALID_HANDLE_VALUE,
            "open key without READ_CONTROL"
        );
        let file = unsafe { fs::File::from_raw_handle(handle) };
        let error = windows_tls::validate_private_key_handle(&file)
            .expect_err("ACL inspection denial must fail closed");
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
    }

    #[test]
    fn windows_tls_reparse_points_are_rejected() {
        let dir = TempDir::new("reparse");
        let real_dir = dir.path().join("real");
        fs::create_dir_all(&real_dir).expect("create real directory");
        let (_, real_key_path, _) = write_tls_fixture(&real_dir, "reparse");
        apply_secure_key_acl(&real_key_path);

        let junction_parent = dir.path().join("linked-parent");
        make_junction(&junction_parent, &real_dir);
        let linked_key = junction_parent.join(real_key_path.file_name().unwrap());
        let error = windows_tls::validate_private_key_file(&linked_key)
            .expect_err("parent junction must be rejected");
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        assert!(
            error.to_string().contains("parent directory"),
            "unexpected parent junction error: {error}"
        );
        fs::remove_dir(&junction_parent).expect("remove parent junction");
        assert!(
            real_key_path.exists(),
            "junction cleanup must not remove the target key"
        );

        let target_dir = dir.path().join("target-dir");
        fs::create_dir_all(&target_dir).expect("create target directory");
        let junction_key_path = dir.path().join("linked-key");
        make_junction(&junction_key_path, &target_dir);
        assert!(
            windows_tls::validate_private_key_file(&junction_key_path).is_err(),
            "junction used as key path must be rejected"
        );
        fs::remove_dir(&junction_key_path).expect("remove key junction");

        let symlink_path = dir.path().join("linked-key-file");
        if std::os::windows::fs::symlink_file(&real_key_path, &symlink_path).is_ok() {
            let error = windows_tls::validate_private_key_file(&symlink_path)
                .expect_err("symlink private key must be rejected");
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
            fs::remove_file(&symlink_path).expect("remove key symlink");
        }
    }

    #[tokio::test]
    async fn windows_tls_startup_refuses_insecure_private_key() {
        ensure_crypto_provider();
        let dir = TempDir::new("startup-refuse");
        let (certificate_path, private_key_path, private_key) =
            write_tls_fixture(dir.path(), "startup-refuse");
        // A new file in the temporary directory has inherited, permissive permissions.
        let snapshot = inspect_path_acl(&private_key_path);
        assert!(
            !snapshot.protected
                || snapshot.entries.len() > 1
                || snapshot
                    .entries
                    .iter()
                    .any(|entry| entry.sid != test_user_sid()),
            "test key must start with an insecure ACL: {snapshot:?}"
        );
        let config = test_config(certificate_path, private_key_path);
        let error = config
            .load_tls_config()
            .await
            .expect_err("Host API TLS startup must refuse an insecure private key");
        assert_eq!(
            error_kind(error.as_ref()),
            Some(io::ErrorKind::PermissionDenied)
        );
        let message = error.to_string();
        assert!(
            !message.contains("BEGIN PRIVATE KEY") && !message.contains(&private_key),
            "TLS startup error must not expose private-key contents"
        );
    }

    #[tokio::test]
    async fn windows_tls_startup_succeeds_with_protected_key_and_valid_tls() {
        ensure_crypto_provider();
        let dir = TempDir::new("startup-succeed");
        let (certificate_path, private_key_path, _) =
            write_tls_fixture(dir.path(), "startup-succeed");
        // The public certificate keeps its normal inherited permissions.
        let certificate_snapshot = inspect_path_acl(&certificate_path);
        assert!(
            !certificate_snapshot.protected
                || certificate_snapshot.entries.len() > 1
                || certificate_snapshot
                    .entries
                    .iter()
                    .any(|entry| entry.sid != test_user_sid()),
            "test certificate should exercise normal public permissions"
        );
        apply_secure_key_acl(&private_key_path);

        let config = test_config(certificate_path, private_key_path);
        config
            .load_tls_config()
            .await
            .expect("Host API TLS startup must succeed with a protected key and valid TLS files");
    }

    #[test]
    fn windows_tls_public_certificate_access_remains_functional() {
        let dir = TempDir::new("certificate-public");
        let (certificate_path, _, _) = write_tls_fixture(dir.path(), "certificate-public");
        let expected = fs::read(&certificate_path).expect("read certificate fixture");
        let user = test_user_sid();
        apply_test_acl(
            &certificate_path,
            &format!("D:P(A;;GR;;;{EVERYONE_SID})(A;;GR;;;{user})"),
            true,
        )
        .expect("apply public certificate DACL");
        let snapshot = inspect_path_acl(&certificate_path);
        assert!(snapshot.protected);
        assert!(
            snapshot
                .entries
                .iter()
                .any(|entry| entry.sid == EVERYONE_SID),
            "certificate test ACL must include Everyone read: {snapshot:?}"
        );
        windows_tls::validate_certificate_file(&certificate_path)
            .expect("public certificate validation must allow public read access");
        let bytes = windows_tls::read_validated_certificate(&certificate_path)
            .expect("public certificate must remain readable");
        assert_eq!(bytes, expected);
    }
}

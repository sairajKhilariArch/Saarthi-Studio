# Desktop Host Token Lifecycle (Step 2)

Status: implementation candidate; review and run the included Rust tests on the target checkout before merging. Windows ACL protection is implemented for both the Host API token verifier and the TLS private key. The Windows HTTPS listener remains opt-in and must pass the actual HTTPS startup verification described below on the target Windows host before release.

## Scope

Step 2 adds a local, offline CLI to create, inspect, rotate, and revoke one bearer token for the future Android-to-desktop host API. It does **not** start a remote listener, add HTTP authentication middleware, change the existing listener bind address, or modify the Android app.

## Commands

Run these from the repository root:

```bash
cargo run --manifest-path app/Cargo.toml -- host-token create
cargo run --manifest-path app/Cargo.toml -- host-token status
cargo run --manifest-path app/Cargo.toml -- host-token rotate
cargo run --manifest-path app/Cargo.toml -- host-token revoke
```

`create` refuses to overwrite an active token. `rotate` replaces the verifier and invalidates the prior token. `revoke` removes the verifier; repeating it is safe. `status` displays only whether a token exists and the creation timestamp. The newly generated token is printed once by the explicit local command because Android pairing is not implemented yet; the CLI must not be invoked from a network request or logged by the application.

## Storage and verification

- Verifier path: `~/.config/free-ai-studio/host-auth.json` (alongside the desktop config, but as a separate file).
- Token format: `sarthi_host_v1_` followed by 32 cryptographically random bytes encoded as 64 lowercase hex characters (256 bits of entropy).
- Disk stores only SHA-256 of the complete token, schema version and creation timestamp. It never stores the raw bearer token.
- File mode is enforced as `0600`; containing directory is enforced as `0700` on Unix. Existing permissive verifier-file modes are rejected. Symlinks and non-regular verifier paths are rejected during verification.
- On Windows, the configuration directory and verifier file are enforced with a protected DACL that grants full access only to the current Windows user and LocalSystem (`NT AUTHORITY\SYSTEM`). Existing unprotected, inherited or permissively granted ACL entries are rejected. Symlinks, junctions and other reparse points are rejected.
- A private same-directory temporary file is created with exclusive creation, protected on its open handle, flushed, and atomically renamed; verifier checks read the current file each time, so local rotation/revocation does not require restarting the server.
- Token hash comparison uses a constant-time equality primitive.
- One active token is supported in this phase. There is no expiry policy, multi-device registry, per-token scope, or audit history yet.

## Windows ACL protection

Windows does not enforce Unix mode bits. The token store therefore uses Win32 security APIs through the pinned `windows-sys` crate (feature-gated to Windows builds) and fails closed instead of treating file attributes as protection.

### Protected identities and DACL

Only two identities receive access:

- The current process user SID, read from the process token (`TokenUser`).
- LocalSystem (`NT AUTHORITY\SYSTEM`, SID `S-1-5-18`), the minimum system identity needed for OS-level service, backup and recovery access.

`Everyone`, `BUILTIN\Users`, `Authenticated Users` and `BUILTIN\Administrators` receive no ACE from this module. No configuration option can disable or relax ACL enforcement.

The security descriptor is built from the following SDDL and applied with `SetSecurityInfo` on an already-open handle. The `D:P` prefix sets `SE_DACL_PROTECTED`, so inheritance from the user profile or parent folders cannot add access:

- Directory (`~/.config/free-ai-studio`): `D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;<current-user-SID>)`. `OICI` makes the two ACEs inheritable by children, so files created in the directory inherit only the same two identities before their own protected DACL is applied.
- Verifier file (`host-auth.json`): `D:P(A;;FA;;;SY)(A;;FA;;;<current-user-SID>)`.

`FA` is `FILE_ALL_ACCESS` (the full file access mask, including read, write, delete, read-control and write-DAC). The DACL is set and then read back from the same handle with `GetSecurityInfo` and verified. Validation rejects:

- a missing or NULL DACL;
- a DACL without `SE_DACL_PROTECTED`;
- any inherited ACE (`INHERITED_ACE`);
- any ACE that is not `ACCESS_ALLOWED_ACE_TYPE`;
- any SID other than the current user or LocalSystem;
- any access mask other than `FILE_ALL_ACCESS`;
- a DACL that is missing either required identity.

### Verifier creation, replacement and failure behavior

- **Create:** the directory is created or opened as an existing directory handle, its protected DACL is applied and verified, and an existing verifier is checked before any write. A temporary file is created with `CREATE_NEW` in the same directory using a handle that includes `WRITE_DAC` and `DELETE` access. Its protected file DACL is applied and verified on that open handle before any bytes are written. After writing and flushing, the handle is used with `SetFileInformationByHandle(FileRenameInfoEx)` and the `REPLACE_IF_EXISTS | POSIX_SEMANTICS` flags to replace `host-auth.json` atomically. The temporary handle is never closed to make room for a delete-then-rename sequence; there is no window in which the verifier name is missing. The new destination ACL is verified after replacement.
- **Rotate:** the parent directory is first protected under the policy above. An existing verifier is then validated before any replacement; if its ACL is insecure, rotation returns `PermissionDenied` and leaves the old verifier and token unchanged. If replacement fails (for example, another handle does not share delete access), the old verifier remains active and the temporary file is removed. `FileRenameInfoEx` with POSIX semantics requires Windows 10 version 1809 or later and a filesystem that supports it; if the API is not supported, replacement fails closed rather than falling back to a non-atomic delete-then-rename.
- **Read and verify:** the verifier is opened with `FILE_FLAG_OPEN_REPARSE_POINT`, checked for reparse-point/file type and size on the handle, its DACL and the parent directory DACL are validated, and only then are bytes read from that same handle. Opening, inspection, or validation failures return an error (fail closed).
- **Revoke:** the file and parent directory ACLs are validated on open handles first. Deletion uses `SetFileInformationByHandle(FileDispositionInfo)` on the verified handle, so an insecure verifier is not deleted and a permission error cannot be bypassed by path fallback. Removal is confirmed before returning success.
- **Reparse points:** the verifier, its parent directory and temporary files are rejected if metadata or the opened handle reports `FILE_ATTRIBUTE_REPARSE_POINT`. Junctions and symlinks are both rejected.
- **Startup:** the Host API startup path calls `HostTokenStore::status()`, which performs the same Windows ACL validation. A missing, unprotected, or unreadable verifier aborts startup; there is no permissive fallback.

The raw bearer token is never written to disk on any platform. Only the SHA-256 verifier, schema version and creation timestamp are stored.

### Windows security testing

Run the Windows-only ACL tests on a real Windows machine from the repository root:

```powershell
cargo test --manifest-path app/Cargo.toml --no-default-features --locked host_auth::
```

Or run the Host API, security, transport and authentication tests together:

```powershell
cargo test --manifest-path app/Cargo.toml --no-default-features --locked host_
```

The Windows tests read real security descriptors from the filesystem with `GetNamedSecurityInfoW`, `GetSecurityDescriptorControl`, `GetAclInformation` and `GetAce`; they do not use mocked ACL results. They cover protected directory and file DACLs, current-user access, unexpected principals (including `Everyone`), unprotected and inherited ACLs, unexpected directory ACLs, failed ACL inspection when `READ_CONTROL` is absent, secure rotation, refusal to rotate or revoke an insecure verifier, atomic replacement without a missing-file window, cleanup after a blocked replacement, idempotent revocation, and reparse-point rejection using directory junctions (plus file symlinks when the account has symlink privilege). Temporary directories are created under the system temp directory and removed by test cleanup.

On Unix, the existing mode-bit tests remain in the same module under `#[cfg(unix)]` and must be run on a Unix host (for example `cargo test --manifest-path app/Cargo.toml --no-default-features --locked host_auth::`). Windows-only tests do not run on Unix and Unix mode tests are not executed on Windows.

## Windows TLS private-key protection (Host API transport)

`app/src/server/host_transport.rs` validates the TLS certificate and private key before loading them. On Windows it uses Win32 security APIs directly and fails closed. The Host API stays disabled by default on every platform; Unix mode-bit enforcement is unchanged, and platforms that are neither Unix nor Windows fail closed.

### Allowed identities and access permissions

The private-key DACL is stricter than the token-verifier DACL:

- Only the current process user SID (read from the process token, `TokenUser`) may receive access. `Everyone`, `BUILTIN\Users`, `Authenticated Users`, `BUILTIN\Administrators` and LocalSystem do not receive private-key ACEs. LocalSystem is not required to load the TLS key, so it is rejected like any other unexpected DACL identity.
- The file owner must be the current user, LocalSystem (`S-1-5-18`), or `BUILTIN\Administrators` (`S-1-5-32-544`). Windows gives an owner implicit `READ_CONTROL` and `WRITE_DAC`; an unrelated owner could rewrite the DACL and is rejected. The application never changes ownership or repairs an existing ACL.
- The DACL must be protected (`SE_DACL_PROTECTED`).
- Every ACE must be an explicit `ACCESS_ALLOWED_ACE_TYPE` ACE for the current user, with no `INHERITED_ACE` flag. The union of the current user's ACE masks must grant at least `FILE_READ_DATA | READ_CONTROL | FILE_READ_ATTRIBUTES` (`0x00020081`).
- The allowed mask is `FILE_GENERIC_READ` (`1179785`, `0x00120089`): read data, read attributes, read extended attributes, read control and synchronize. Any write, append, execute, delete, `WRITE_DAC`, `WRITE_OWNER` or other extra right is rejected as excessive.

On Windows, protect a freshly generated private key with the current user's Read right and no inherited ACEs:

```powershell
icacls "C:\path\to\host-key.pem" /inheritance:r /grant:r "$($env:USERNAME):(R)"
icacls "C:\path\to\host-key.pem"
```

The expected `icacls` result has inheritance disabled and one ACE for the current user with `(R)` (Read, Synchronize; numeric mask `1179785`). `/grant:r` replaces explicit rights for that user; any other explicit ACE is rejected by validation and must be removed by the operator. Never grant `(F)`, `(M)`, `(W)`, `(RX)` or access to `Everyone`, `Users`, `Administrators` or `SYSTEM` for the key file.

### Certificate versus private-key protection

The public certificate has no secret to protect and does not need a restrictive ACL. It may keep normal inherited folder permissions and public read access, such as `Everyone:(R)`. It must still be a non-empty regular file, must not be a symlink or reparse point, and its immediate parent directory must not be a symlink or junction. Rustls still verifies that the certificate and private key parse and match during startup, and clients still verify the server certificate normally. Do not use `curl -k`, Android trust-all code, or any other certificate-verification bypass.

### ACL validation and file-handle rules

The private key is validated as follows on Windows:

1. Open the key with `CreateFileW`, `FILE_FLAG_OPEN_REPARSE_POINT`, and read/read-control access (`FILE_READ_DATA | FILE_READ_ATTRIBUTES | READ_CONTROL`).
2. Check the opened handle's metadata: regular file, non-empty, and not a reparse point (`FILE_ATTRIBUTE_REPARSE_POINT`).
3. Open the immediate parent directory with `FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT` and reject a symlink or junction parent.
4. Read owner and DACL from the opened file handle with `GetSecurityInfo` (`OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION`). Reject a missing/NULL DACL, missing owner, invalid descriptor, unprotected DACL, inherited ACE, non-allow ACE, unexpected SID, unexpected owner, excessive mask, or missing required read access. Any `GetSecurityInfo`/ACL inspection failure, including access denied, fails closed.
5. For TLS loading, read the exact key bytes from the same validated handle and pass those bytes, together with certificate bytes read from a validated certificate handle, to `RustlsConfig::from_pem`. This closes the path-swap window between validation and TLS parsing. Error messages and logs never include private-key contents.
6. Insecure existing keys are rejected, never silently re-ACLed, repaired or modified. If the ACL is wrong, startup fails and the operator must correct the ACL and restart.

Certificate files use the same handle-based open, regular/non-empty/non-reparse check and immediate-parent reparse check, but no private-key ACL or owner policy.

### Reparse-point protection

The final certificate/key file and its immediate parent directory are opened with `FILE_FLAG_OPEN_REPARSE_POINT` and checked on the opened handle for `FILE_ATTRIBUTE_REPARSE_POINT` or symlink type. File symlinks, directory junctions and other reparse points are rejected. Reading bytes from the validated handle prevents a final-path swap after validation; deeper ancestors above the immediate parent are not audited and should be directories controlled by the current user.

### Startup failure behavior

- `RemoteListenerConfig::from_env()` validates both TLS files before returning a configuration.
- `RemoteListenerConfig::load_tls_config()` validates and reads both files through validated handles again on Windows, then builds the Rustls configuration.
- Any missing, empty, malformed, symlinked, junctioned, unreadable, insecure or irreparably permissioned file aborts startup before the remote socket is bound. There is no permissive fallback and no option to skip key ACL validation.
- The Phase 2.5 token-verifier check still runs at startup and on every verification. Token ACL enforcement is unchanged.
- The listener remains opt-in through `FREE_AI_STUDIO_HOST_API_ENABLED=true` and binds only approved loopback/private/link-local/VPN addresses.

### Manual Windows HTTPS validation

Unit tests alone do not prove the HTTPS listener works. On a real Windows machine, run this check from the repository root with PowerShell:

```powershell
# Throwaway test certificate with IP SAN 127.0.0.1 (requires OpenSSL).
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes `
  -keyout C:\temp\sarthi-host-tls\host-key.pem -out C:\temp\sarthi-host-tls\host-cert.pem `
  -days 2 -subj "/CN=127.0.0.1" -addext "subjectAltName=IP:127.0.0.1"

# Protect only the private key. The certificate stays normally readable.
icacls "C:\temp\sarthi-host-tls\host-key.pem" /inheritance:r /grant:r "$($env:USERNAME):(R)"
icacls "C:\temp\sarthi-host-tls\host-key.pem"

$env:FREE_AI_STUDIO_HOME = "C:\temp\sarthi-host-home"
cargo run --manifest-path app/Cargo.toml --no-default-features --locked -- host-token create

$env:FREE_AI_STUDIO_HOST_API_ENABLED = "true"
$env:FREE_AI_STUDIO_HOST_API_BIND = "127.0.0.1"
$env:FREE_AI_STUDIO_HOST_API_PORT = "8766"
$env:FREE_AI_STUDIO_HOST_API_TLS_CERT = "C:\temp\sarthi-host-tls\host-cert.pem"
$env:FREE_AI_STUDIO_HOST_API_TLS_KEY = "C:\temp\sarthi-host-tls\host-key.pem"
cargo run --manifest-path app/Cargo.toml --no-default-features --locked -- --headless
```

In a second terminal, verify TLS with the test certificate (never `-k`):

```powershell
curl.exe --cacert C:\temp\sarthi-host-tls\host-cert.pem -i https://127.0.0.1:8766/api/host/v1/health
# Expected: HTTP 401 without a token.
curl.exe --cacert C:\temp\sarthi-host-tls\host-cert.pem -H "Authorization: Bearer <token>" -i https://127.0.0.1:8766/api/host/v1/health
# Expected: HTTP 200 with the active token.
```

Then repeat startup with an insecure key ACL (for example `icacls ... /inheritance:r /grant:r "$($env:USERNAME):(F)"` or restored inherited permissions). Startup must fail with a private-key permission error and the HTTPS port must not listen. Restore the secure ACL afterward, stop the server, and delete the throwaway home, certificate and key files.

Validation record from Phase 2.6: this manual check was run on Windows 11 Home Single Language (build 26300, local NTFS) under a standard user account. With a protected Read-only key ACL, the HTTPS listener started, refused connections without the test CA certificate, returned 401 without a token or with a wrong token, returned 200 with the active token, and rejected the old token after rotation without restarting the server. With inherited permissions and with a protected Full-control key ACL, startup failed with a private-key permission error, no HTTPS port listened, and the key ACL was not changed by the failed startup. Re-run the check on the target Windows host and filesystem before release.

### Windows test instructions

Run these on a real Windows machine from the repository root:

```powershell
cargo fmt --manifest-path app/Cargo.toml --check
cargo test --manifest-path app/Cargo.toml --no-default-features --locked host_transport::
cargo test --manifest-path app/Cargo.toml --no-default-features --locked host_auth::
cargo test --manifest-path app/Cargo.toml --no-default-features --locked host_
```

The Windows-only TLS tests create real temporary key/certificate files and apply real DACLs. They inspect descriptors with `GetNamedSecurityInfoW`, `GetSecurityDescriptorControl`, `GetAclInformation` and `GetAce`; ACL results are not mocked. Test certificates are generated at test runtime with the `rcgen` dev-dependency, so no private-key fixture is stored in the repository. The tests cover secure key ACL validation and exact byte reading, current-user required access, unexpected users/groups (`Everyone`, `Users`, `Administrators`, `SYSTEM`), permissive inherited ACLs, unprotected DACLs, NULL and empty DACLs, insecure existing keys with proof that the ACL is not repaired, ACL inspection access denied, junction/reparse-point rejection (file symlink check runs when the account has symlink privilege; directory junctions run without special privilege), startup refusal for an insecure key, startup success with a valid TLS configuration and protected key, and public certificate read access.

### Supported Windows versions and filesystem limitations

- Overall Host API support requires Windows 10 version 1809 or later because Phase 2.5 atomic token replacement uses `FileRenameInfoEx` with POSIX semantics. The TLS ACL APIs work on older Windows versions, but this project does not claim Host API support below Windows 10 1809.
- Use local NTFS filesystems. NTFS stores the security descriptors and reparse attributes validated here. FAT32 and exFAT do not support ACLs; ReFS, network/SMB shares, cloud-sync placeholder directories and unusual filter drivers may not preserve the expected descriptors or reparse behavior. Unsupported or unreadable cases fail closed rather than falling back.
- The key path should be a local absolute path in a directory controlled by the current user. The immediate parent directory's reparse status is checked, but its ACL is not audited by this module.
- Validation targets the process user token. A service or scheduled task running under a different Windows account needs a private key owned by and ACL-granted to that same account.

### Remaining security limitations

- ACLs protect the key from other standard Windows accounts, not from processes running as the same user, LocalSystem/administrators with ownership or backup privileges, or kernel-level malware. The private key is loaded into process memory and is not zeroized after Rustls parses it.
- Owner validation accepts the current user, LocalSystem and `BUILTIN\Administrators`; those OS identities can already take ownership or bypass file ACLs. The application does not change ownership or silently repair ACLs.
- Only the key file's owner/DACL and the final file and immediate parent reparse state are checked. Parent/ancestor directory permissions and deeper ancestor reparse points are not audited; place the key in a protected directory.
- The certificate's owner and DACL are not restricted because the certificate is public. Certificate trust, SAN/hostname matching, validity dates and revocation are client-side responsibilities; the server does not fetch revocation data.
- Startup validates and loads the key once. Replacing or re-ACLing the key file after startup does not change the loaded Rustls configuration until restart. The token verifier, in contrast, is revalidated on each verification.
- Unix mode-bit checks (`mode & 0o077 == 0`) and its existing path-based TLS loading are preserved and were not executed on Windows; they must be tested on a Unix host. Non-Unix/non-Windows platforms fail closed.

### Supported Windows behavior and remaining boundary

Windows 10 version 1809 or later is required for the atomic verifier replacement API. The token verifier ACLs, TLS private-key ACL validation and HTTPS listener startup path are implemented for Windows. Enabling `FREE_AI_STUDIO_HOST_API_ENABLED=true` on Windows remains deliberate, opt-in and fail-closed: it requires a protected token verifier, a protected TLS private key, valid matching certificate/key files and an approved bind address. Do not treat Windows Host API support as release-verified until the manual HTTPS validation above succeeds on the target Windows host.

## Security constraints

1. Do not enable host networking until Step 3 authentication middleware uses `HostTokenStore::verify()` for every protected request and the remote router exposes only the contract allow-list.
2. Never accept the host token in a URL, query string, command-line argument, application log, crash report, or analytics event. The CLI prints it to stdout only during a user-invoked create/rotate operation.
3. Android host mode should persist the token through its existing encrypted settings mechanism; this patch does not send any upstream FreeLLMAPI/router API key to Android.
4. Remote traffic must use validated TLS or a private encrypted VPN/tunnel. This token lifecycle alone does not encrypt traffic and is not proof of end-to-end encryption.
5. Unix mode-bit enforcement and Windows ACL enforcement are implemented for the token verifier and its directory, and Windows TLS private-key ACL validation is implemented in `host_transport.rs`. Unknown non-Unix/non-Windows platforms stay fail-closed. The Windows Host API remains opt-in and requires a protected private key and an existing protected token verifier at startup.
6. Since only one token is supported, rotation immediately invalidates every client using the old token. Communicate that to the user before rotation.

## Test coverage included

- Token format and successful verification.
- Raw token absent from verifier storage.
- Malformed/wrong token rejection.
- Refusal to create over an active token.
- Rotation invalidates the old token.
- Revocation invalidates the token and is idempotent.
- Status reports metadata without the token.
- Corrupt verifier fails closed.
- Unix permissive file and directory permissions are rejected (Unix-only tests).
- Windows protected directory and verifier DACLs, required user and LocalSystem access, unexpected principals, unprotected and inherited ACLs, ACL inspection denial, secure rotation/revocation, atomic replacement and reparse-point rejection (Windows-only tests).
- Windows TLS private-key protected DACL/owner validation, required current-user read access, unexpected principals, permissive inherited/unprotected/NULL/empty DACLs, ACL inspection denial, no repair of insecure keys, reparse-point rejection, startup refusal and success with real TLS configuration, and public certificate access (Windows-only tests).

## References

- OWASP Secrets Management Cheat Sheet: https://cheatsheetseries.owasp.org/cheatsheets/Secrets_Management_Cheat_Sheet.html
- Rust `getrandom` documentation (OS random source): https://docs.rs/getrandom/0.2.15/getrandom/
- RustCrypto `sha2` documentation: https://docs.rs/sha2/0.10.9/sha2/
- Rust `subtle` documentation: https://docs.rs/subtle/2.6.1/subtle/

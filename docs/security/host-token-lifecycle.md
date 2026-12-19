# Desktop Host Token Lifecycle (Step 2)

Status: implementation candidate; review and run the included Rust tests on the target checkout before merging. Windows ACL protection is implemented and covered by Windows-only tests; the Host API listener itself still stays disabled on Windows until TLS private-key ACL validation exists.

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

### Supported Windows behavior and remaining boundary

Windows 10 version 1809 or later is required for the atomic verifier replacement API. The token verifier's ACL protection does not by itself enable the remote Host API on Windows: `host_transport.rs` still rejects TLS private-key validation on non-Unix platforms, so enabling `FREE_AI_STUDIO_HOST_API_ENABLED=true` on Windows remains fail-closed until that separate transport work is implemented and tested. Token creation, status, rotation and revocation through the local `host-token` CLI are protected by the ACLs described above on Windows.

## Security constraints

1. Do not enable host networking until Step 3 authentication middleware uses `HostTokenStore::verify()` for every protected request and the remote router exposes only the contract allow-list.
2. Never accept the host token in a URL, query string, command-line argument, application log, crash report, or analytics event. The CLI prints it to stdout only during a user-invoked create/rotate operation.
3. Android host mode should persist the token through its existing encrypted settings mechanism; this patch does not send any upstream FreeLLMAPI/router API key to Android.
4. Remote traffic must use validated TLS or a private encrypted VPN/tunnel. This token lifecycle alone does not encrypt traffic and is not proof of end-to-end encryption.
5. Unix mode-bit enforcement and Windows ACL enforcement are implemented for the token verifier and its directory. The remote listener still requires TLS private-key ACL validation; `host_transport.rs` keeps non-Unix platforms fail-closed for that separate check.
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

## References

- OWASP Secrets Management Cheat Sheet: https://cheatsheetseries.owasp.org/cheatsheets/Secrets_Management_Cheat_Sheet.html
- Rust `getrandom` documentation (OS random source): https://docs.rs/getrandom/0.2.15/getrandom/
- RustCrypto `sha2` documentation: https://docs.rs/sha2/0.10.9/sha2/
- Rust `subtle` documentation: https://docs.rs/subtle/2.6.1/subtle/

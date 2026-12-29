//! Writing switched account credentials to `~/.gemini/` (with restricted permissions)
//! and Windows Credential Manager (`advapi32` CredWriteW).

use std::path::{Path, PathBuf};

use serde::Serialize;

use super::SwitchCredentials;
use super::detect::home_dir;

#[cfg(windows)]
const LEGACY_KEYRING_TARGET: &str = "gemini:antigravity";
#[cfg(windows)]
const LEGACY_KEYRING_USER: &str = "antigravity";
#[cfg(windows)]
const UNIFIED_KEYRING_TARGET: &str = "gemini:antigravity-unified";

pub(super) fn unified_session_flag_path(gemini_dir: &Path) -> PathBuf {
    gemini_dir.join("antigravity-unified-session")
}

/// Removes `~/.gemini/antigravity-unified-session` so Antigravity loads the
/// legacy `gemini:antigravity` slot whose OAuth client ID matches Wonton's
/// refresh tokens (avoiding `unauthorized_client` on the ~55-minute refresh).
pub(super) fn clear_unified_session_flag(gemini_dir: &Path) -> Result<(), String> {
    let flag_path = unified_session_flag_path(gemini_dir);
    match std::fs::remove_file(&flag_path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(format!(
            "移除统一会话标记 {} 失败：{err}",
            flag_path.display()
        )),
    }
}

pub(super) fn normalize_expiry_secs(expires_at_ms: i64) -> i64 {
    if expires_at_ms > 10_000_000_000 {
        expires_at_ms / 1000
    } else {
        expires_at_ms
    }
}

pub(super) fn build_keyring_json(creds: &SwitchCredentials) -> Result<String, String> {
    #[derive(Serialize)]
    struct TokenDetails<'a> {
        access_token: &'a str,
        token_type: &'static str,
        refresh_token: &'a str,
        expiry: String,
        expires_in: i64,
    }
    #[derive(Serialize)]
    struct KeyringPayload<'a> {
        token: TokenDetails<'a>,
        auth_method: &'static str,
        id_token_email: &'a str,
    }
    let expiry_secs = normalize_expiry_secs(creds.expires_at_ms);
    let payload = KeyringPayload {
        token: TokenDetails {
            access_token: &creds.access_token,
            token_type: "Bearer",
            refresh_token: &creds.refresh_token,
            expiry: crate::format::rfc3339_utc_secs(expiry_secs),
            expires_in: 3599,
        },
        auth_method: "consumer",
        id_token_email: &creds.email,
    };
    serde_json::to_string(&payload).map_err(|e| format!("序列化凭据失败：{e}"))
}

fn create_restricted_dir_all(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("创建目录 {} 失败：{e}", dir.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
            .map_err(|e| format!("设置目录权限 {} 失败：{e}", dir.display()))?;
    }
    Ok(())
}

pub(super) const CRED_MAX_CREDENTIAL_BLOB_SIZE: usize = 2560;

pub(super) fn validate_credential_blob_size(len: usize) -> Result<(), String> {
    if len > CRED_MAX_CREDENTIAL_BLOB_SIZE {
        return Err(format!(
            "凭据数据过大（{len} 字节，超过 Windows 凭据管理器上限 {CRED_MAX_CREDENTIAL_BLOB_SIZE} 字节）"
        ));
    }
    Ok(())
}

#[cfg(windows)]
pub(super) fn validate_keyring_payload_size(creds: &SwitchCredentials) -> Result<(), String> {
    let legacy_json = build_keyring_json(creds)?;
    validate_credential_blob_size(legacy_json.len())
}

pub(super) fn write_restricted_file(path: &Path, contents: &[u8]) -> Result<(), String> {
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("cred");
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_path = parent.join(format!(".{file_name}.tmp.{}.{seq}", std::process::id()));

    let write_res = (|| -> std::io::Result<()> {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts.open(&tmp_path)?;
        file.write_all(contents)?;
        file.sync_all()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tmp_path, std::fs::Permissions::from_mode(0o600))?;
        }
        std::fs::rename(&tmp_path, path)?;
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(format!("写入文件 {} 失败：{err}", path.display()));
    }
    Ok(())
}

pub(super) fn write_file_credentials(
    creds: &SwitchCredentials,
    sync_agy_cli: bool,
) -> Result<(), String> {
    let home = home_dir().ok_or_else(|| "无法定位用户主目录".to_owned())?;
    write_file_credentials_to_dir(&home.join(".gemini"), creds, sync_agy_cli)
}

pub(super) fn write_file_credentials_to_dir(
    gemini_dir: &Path,
    creds: &SwitchCredentials,
    sync_agy_cli: bool,
) -> Result<(), String> {
    create_restricted_dir_all(gemini_dir)?;

    let keyring_json = build_keyring_json(creds)?;
    write_restricted_file(
        &gemini_dir.join("jetski-standalone-oauth-token"),
        keyring_json.as_bytes(),
    )?;

    if sync_agy_cli {
        let cli_dir = gemini_dir.join("antigravity-cli");
        create_restricted_dir_all(&cli_dir)?;
        write_restricted_file(
            &cli_dir.join("antigravity-oauth-token"),
            keyring_json.as_bytes(),
        )?;
    }

    #[derive(Serialize)]
    struct OAuthCreds<'a> {
        access_token: &'a str,
        refresh_token: &'a str,
        token_type: &'static str,
        expiry_date: i64,
        scope: &'static str,
    }
    let expiry_ms = if creds.expires_at_ms > 10_000_000_000 {
        creds.expires_at_ms
    } else {
        creds.expires_at_ms * 1000
    };
    let oauth_json = serde_json::to_string_pretty(&OAuthCreds {
        access_token: &creds.access_token,
        refresh_token: &creds.refresh_token,
        token_type: "Bearer",
        expiry_date: expiry_ms,
        scope: "https://www.googleapis.com/auth/userinfo.email openid https://www.googleapis.com/auth/cloud-platform https://www.googleapis.com/auth/userinfo.profile",
    })
    .map_err(|e| format!("序列化 oauth_creds 失败：{e}"))?;
    write_restricted_file(&gemini_dir.join("oauth_creds.json"), oauth_json.as_bytes())?;

    #[derive(Serialize)]
    struct GoogleAccounts<'a> {
        active: &'a str,
        old: [&'a str; 0],
    }
    let accounts_json = serde_json::to_string_pretty(&GoogleAccounts {
        active: &creds.email,
        old: [],
    })
    .map_err(|e| format!("序列化 google_accounts 失败：{e}"))?;
    write_restricted_file(
        &gemini_dir.join("google_accounts.json"),
        accounts_json.as_bytes(),
    )?;
    Ok(())
}

#[cfg(windows)]
pub(super) struct KeyringEntrySnapshot {
    target: &'static str,
    user_name: String,
    secret: Vec<u8>,
}

#[cfg(windows)]
pub(super) struct WindowsKeyringSnapshot {
    legacy: Option<KeyringEntrySnapshot>,
    unified: Option<KeyringEntrySnapshot>,
}

#[cfg(windows)]
mod win_cred {
    use super::KeyringEntrySnapshot;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;

    const CRED_TYPE_GENERIC: u32 = 1;
    const CRED_PERSIST_LOCAL_MACHINE: u32 = 2;
    const ERROR_NOT_FOUND: i32 = 1168;

    #[repr(C)]
    #[allow(clippy::upper_case_acronyms)]
    struct FILETIME {
        dw_low_date_time: u32,
        dw_high_date_time: u32,
    }

    #[repr(C)]
    #[allow(clippy::upper_case_acronyms)]
    struct CREDENTIALW {
        flags: u32,
        cred_type: u32,
        target_name: *const u16,
        comment: *const u16,
        last_written: FILETIME,
        credential_blob_size: u32,
        credential_blob: *const u8,
        persist: u32,
        attribute_count: u32,
        attributes: *const std::ffi::c_void,
        target_alias: *const u16,
        user_name: *const u16,
    }

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn CredReadW(
            target_name: *const u16,
            type_: u32,
            flags: u32,
            credential: *mut *mut CREDENTIALW,
        ) -> i32;
        fn CredFree(buffer: *mut std::ffi::c_void);
        fn CredWriteW(credential: *const CREDENTIALW, flags: u32) -> i32;
        fn CredDeleteW(target_name: *const u16, type_: u32, flags: u32) -> i32;
    }

    fn encode_wide(value: &str) -> Vec<u16> {
        std::ffi::OsStr::new(value)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    unsafe fn decode_wide_ptr(ptr: *const u16) -> String {
        if ptr.is_null() {
            return String::new();
        }
        let mut len = 0usize;
        while unsafe { *ptr.add(len) } != 0 {
            len += 1;
        }
        let slice = unsafe { std::slice::from_raw_parts(ptr, len) };
        String::from_utf16_lossy(slice)
    }

    pub(super) fn read(target: &'static str) -> Result<Option<KeyringEntrySnapshot>, String> {
        let target_wide = encode_wide(target);
        let mut cred_ptr: *mut CREDENTIALW = ptr::null_mut();
        unsafe {
            if CredReadW(target_wide.as_ptr(), CRED_TYPE_GENERIC, 0, &mut cred_ptr) == 0 {
                let err = std::io::Error::last_os_error();
                if err.raw_os_error() == Some(ERROR_NOT_FOUND) {
                    return Ok(None);
                }
                return Err(format!("读取系统凭据管理器（{target}）失败：{err}"));
            }
            let cred = &*cred_ptr;
            let user_name = decode_wide_ptr(cred.user_name);
            let secret = if cred.credential_blob.is_null() || cred.credential_blob_size == 0 {
                Vec::new()
            } else {
                std::slice::from_raw_parts(cred.credential_blob, cred.credential_blob_size as usize)
                    .to_vec()
            };
            CredFree(cred_ptr.cast());
            Ok(Some(KeyringEntrySnapshot {
                target,
                user_name,
                secret,
            }))
        }
    }

    pub(super) fn delete(target: &str) {
        let target_wide = encode_wide(target);
        unsafe {
            if CredDeleteW(target_wide.as_ptr(), CRED_TYPE_GENERIC, 0) == 0 {
                let err = std::io::Error::last_os_error();
                if err.raw_os_error() != Some(ERROR_NOT_FOUND) {
                    log::warn!("清理系统凭据管理器（{target}）失败：{err}");
                }
            }
        }
    }

    pub(super) fn write(target: &str, user_name: &str, secret: &[u8]) -> Result<(), String> {
        super::validate_credential_blob_size(secret.len())?;
        let blob_size = u32::try_from(secret.len()).map_err(|_| "凭据数据大小溢出".to_owned())?;
        let target_wide = encode_wide(target);
        let user_wide = encode_wide(user_name);

        let cred = CREDENTIALW {
            flags: 0,
            cred_type: CRED_TYPE_GENERIC,
            target_name: target_wide.as_ptr(),
            comment: ptr::null(),
            last_written: FILETIME {
                dw_low_date_time: 0,
                dw_high_date_time: 0,
            },
            credential_blob_size: blob_size,
            credential_blob: secret.as_ptr(),
            persist: CRED_PERSIST_LOCAL_MACHINE,
            attribute_count: 0,
            attributes: ptr::null(),
            target_alias: ptr::null(),
            user_name: user_wide.as_ptr(),
        };

        // CredWriteW atomically replaces an existing credential with the same target/type.
        unsafe {
            if CredWriteW(&cred, 0) == 0 {
                let err = std::io::Error::last_os_error();
                return Err(format!("写入系统凭据管理器（{target}）失败：{err}"));
            }
        }
        Ok(())
    }
}

#[cfg(windows)]
pub(super) fn snapshot_windows_keyring() -> Result<WindowsKeyringSnapshot, String> {
    Ok(WindowsKeyringSnapshot {
        legacy: win_cred::read(LEGACY_KEYRING_TARGET)?,
        unified: win_cred::read(UNIFIED_KEYRING_TARGET)?,
    })
}

#[cfg(windows)]
pub(super) fn restore_windows_keyring(snapshot: &WindowsKeyringSnapshot) {
    match &snapshot.legacy {
        Some(entry) => {
            if let Err(err) = win_cred::write(entry.target, &entry.user_name, &entry.secret) {
                log::warn!("回滚系统凭据管理器（{}）失败：{err}", entry.target);
            }
        }
        None => win_cred::delete(LEGACY_KEYRING_TARGET),
    }
    match &snapshot.unified {
        Some(entry) => {
            if let Err(err) = win_cred::write(entry.target, &entry.user_name, &entry.secret) {
                log::warn!("回滚系统凭据管理器（{}）失败：{err}", entry.target);
            }
        }
        None => win_cred::delete(UNIFIED_KEYRING_TARGET),
    }
}

#[cfg(windows)]
pub(super) fn write_windows_keyring(creds: &SwitchCredentials) -> Result<(), String> {
    let legacy_json = build_keyring_json(creds)?;
    win_cred::write(
        LEGACY_KEYRING_TARGET,
        LEGACY_KEYRING_USER,
        legacy_json.as_bytes(),
    )?;
    // Wonton's refresh tokens belong to the legacy Antigravity OAuth client ID.
    // Leaving the unified slot or its flag file active causes Antigravity v2.40+
    // to call refreshUnifiedToken with a different client ID (~55 min later),
    // failing with `oauth2: "unauthorized_client"`.
    win_cred::delete(UNIFIED_KEYRING_TARGET);
    if let Some(home) = home_dir()
        && let Err(err) = clear_unified_session_flag(&home.join(".gemini"))
    {
        log::warn!("{err}");
    }
    Ok(())
}

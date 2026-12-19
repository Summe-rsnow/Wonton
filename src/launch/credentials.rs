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
#[cfg(windows)]
const UNIFIED_KEYRING_USER: &str = "antigravity-unified";

pub(super) fn unified_session_flag_path(gemini_dir: &Path) -> PathBuf {
    gemini_dir.join("antigravity-unified-session")
}

pub(super) fn should_write_unified_keyring(gemini_dir: &Path, unified_cred_exists: bool) -> bool {
    unified_cred_exists || unified_session_flag_path(gemini_dir).is_file()
}

pub(super) fn normalize_expiry_secs(expires_at_ms: i64) -> i64 {
    if expires_at_ms > 10_000_000_000 {
        expires_at_ms / 1000
    } else {
        expires_at_ms
    }
}

fn build_keyring_json_with_mode(
    creds: &SwitchCredentials,
    unified: bool,
) -> Result<String, String> {
    #[derive(Serialize)]
    struct TokenDetails<'a> {
        access_token: &'a str,
        token_type: &'static str,
        refresh_token: &'a str,
        expiry: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        expires_in: Option<i64>,
    }
    #[derive(Serialize)]
    struct KeyringPayload<'a> {
        token: TokenDetails<'a>,
        auth_method: &'static str,
        #[serde(skip_serializing_if = "Option::is_none")]
        unified: Option<bool>,
        id_token_email: &'a str,
    }
    let expiry_secs = normalize_expiry_secs(creds.expires_at_ms);
    let payload = KeyringPayload {
        token: TokenDetails {
            access_token: &creds.access_token,
            token_type: "Bearer",
            refresh_token: &creds.refresh_token,
            expiry: crate::format::rfc3339_utc_secs(expiry_secs),
            expires_in: (!unified).then_some(3599),
        },
        auth_method: "consumer",
        unified: unified.then_some(true),
        id_token_email: &creds.email,
    };
    serde_json::to_string(&payload).map_err(|e| format!("序列化凭据失败：{e}"))
}

pub(super) fn build_keyring_json(creds: &SwitchCredentials) -> Result<String, String> {
    build_keyring_json_with_mode(creds, false)
}

pub(super) fn build_unified_keyring_json(creds: &SwitchCredentials) -> Result<String, String> {
    build_keyring_json_with_mode(creds, true)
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

fn write_restricted_file(path: &Path, contents: &[u8]) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)
            .map_err(|e| format!("打开文件 {} 失败：{e}", path.display()))?;
        file.write_all(contents)
            .map_err(|e| format!("写入文件 {} 失败：{e}", path.display()))?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
            .map_err(|e| format!("设置文件权限 {} 失败：{e}", path.display()))?;
        Ok(())
    }
    #[cfg(not(unix))]
    {
        std::fs::write(path, contents).map_err(|e| format!("写入文件 {} 失败：{e}", path.display()))
    }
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
mod win_cred {
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;

    const CRED_TYPE_GENERIC: u32 = 1;
    const CRED_PERSIST_LOCAL_MACHINE: u32 = 2;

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
        fn CredWriteW(credential: *const CREDENTIALW, flags: u32) -> i32;
        fn CredReadW(
            target_name: *const u16,
            type_: u32,
            flags: u32,
            credential: *mut *mut std::ffi::c_void,
        ) -> i32;
        fn CredDeleteW(target_name: *const u16, type_: u32, flags: u32) -> i32;
        fn CredFree(buffer: *mut std::ffi::c_void);
    }

    fn encode_wide(value: &str) -> Vec<u16> {
        std::ffi::OsStr::new(value)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    pub(super) fn exists(target: &str) -> bool {
        let target_wide = encode_wide(target);
        let mut cred_ptr: *mut std::ffi::c_void = ptr::null_mut();
        unsafe {
            if CredReadW(target_wide.as_ptr(), CRED_TYPE_GENERIC, 0, &mut cred_ptr) != 0 {
                if !cred_ptr.is_null() {
                    CredFree(cred_ptr);
                }
                true
            } else {
                false
            }
        }
    }

    pub(super) fn write(target: &str, user_name: &str, secret: &[u8]) -> Result<(), String> {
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
            credential_blob_size: secret.len() as u32,
            credential_blob: secret.as_ptr(),
            persist: CRED_PERSIST_LOCAL_MACHINE,
            attribute_count: 0,
            attributes: ptr::null(),
            target_alias: ptr::null(),
            user_name: user_wide.as_ptr(),
        };

        unsafe {
            let _ = CredDeleteW(target_wide.as_ptr(), CRED_TYPE_GENERIC, 0);
            if CredWriteW(&cred, 0) == 0 {
                let err = std::io::Error::last_os_error();
                return Err(format!("写入系统凭据管理器（{target}）失败：{err}"));
            }
        }
        Ok(())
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

    let unified_flag_exists =
        home_dir().is_some_and(|home| should_write_unified_keyring(&home.join(".gemini"), false));
    if unified_flag_exists || win_cred::exists(UNIFIED_KEYRING_TARGET) {
        let unified_json = build_unified_keyring_json(creds)?;
        win_cred::write(
            UNIFIED_KEYRING_TARGET,
            UNIFIED_KEYRING_USER,
            unified_json.as_bytes(),
        )?;
    }
    Ok(())
}

//! Writing switched account credentials to `~/.gemini/` (with restricted permissions)
//! and Windows Credential Manager (`advapi32` CredWriteW).

use std::path::Path;

use serde::Serialize;

use super::SwitchCredentials;
use super::detect::home_dir;

fn build_keyring_json(creds: &SwitchCredentials) -> Result<String, String> {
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
    let expiry_secs = if creds.expires_at_ms > 10_000_000_000 {
        creds.expires_at_ms / 1000
    } else {
        creds.expires_at_ms
    };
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
pub(super) fn write_windows_keyring(creds: &SwitchCredentials) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;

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
        fn CredDeleteW(target_name: *const u16, type_: u32, flags: u32) -> i32;
    }

    let json = build_keyring_json(creds)?;
    let target_wide: Vec<u16> = std::ffi::OsStr::new("gemini:antigravity")
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let user_wide: Vec<u16> = std::ffi::OsStr::new("antigravity")
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let secret = json.as_bytes();

    let cred = CREDENTIALW {
        flags: 0,
        cred_type: 1,
        target_name: target_wide.as_ptr(),
        comment: ptr::null(),
        last_written: FILETIME {
            dw_low_date_time: 0,
            dw_high_date_time: 0,
        },
        credential_blob_size: secret.len() as u32,
        credential_blob: secret.as_ptr(),
        persist: 2,
        attribute_count: 0,
        attributes: ptr::null(),
        target_alias: ptr::null(),
        user_name: user_wide.as_ptr(),
    };

    unsafe {
        let _ = CredDeleteW(target_wide.as_ptr(), 1, 0);
        if CredWriteW(&cred, 0) == 0 {
            let err = std::io::Error::last_os_error();
            return Err(format!("写入系统凭据管理器失败：{err}"));
        }
    }
    Ok(())
}

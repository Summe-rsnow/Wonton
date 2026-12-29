//! Storage encryption: CSPRNG AES-256-GCM envelope protected by Windows DPAPI
//! (`CryptProtectData` / `CryptUnprotectData`) on Windows, or a `0600` user key
//! file on Unix, with transparent one-time migration from legacy v1 payloads.

use std::sync::{
    Arc, Mutex, OnceLock,
    atomic::{Ordering, compiler_fence},
};

use base64::Engine as _;
use ring::{
    aead, hkdf,
    rand::{SecureRandom, SystemRandom},
};

fn zero_bytes(buf: &mut [u8]) {
    for byte in buf.iter_mut() {
        unsafe { std::ptr::write_volatile(byte, 0) };
    }
    compiler_fence(Ordering::SeqCst);
}

pub(super) const STORAGE_KEY: &str = "wonton.state.v1";
pub(super) const ENCRYPTED_PREFIX_V2: &str = "wonton:enc:v2:";
const ENCRYPTED_PREFIX_V1: &str = "wonton:enc:v1:";
const V2_AAD: &[u8] = b"wonton.state.v1:v2";
#[cfg(windows)]
const DPAPI_ENTROPY: &[u8] = b"com.xcmm.wonton.storage.v2";

pub(super) struct DecodedStorage {
    pub(super) json: String,
    pub(super) needs_migration: bool,
}

#[cfg(windows)]
mod dpapi {
    use std::ptr;

    const CRYPTPROTECT_UI_FORBIDDEN: u32 = 0x1;

    #[repr(C)]
    struct DataBlob {
        cb_data: u32,
        pb_data: *mut u8,
    }

    #[link(name = "crypt32")]
    unsafe extern "system" {
        fn CryptProtectData(
            p_data_in: *const DataBlob,
            sz_data_descr: *const u16,
            p_optional_entropy: *const DataBlob,
            pv_reserved: *const std::ffi::c_void,
            p_prompt_struct: *const std::ffi::c_void,
            dw_flags: u32,
            p_data_out: *mut DataBlob,
        ) -> i32;

        fn CryptUnprotectData(
            p_data_in: *const DataBlob,
            ppsz_data_descr: *mut *mut u16,
            p_optional_entropy: *const DataBlob,
            pv_reserved: *const std::ffi::c_void,
            p_prompt_struct: *const std::ffi::c_void,
            dw_flags: u32,
            p_data_out: *mut DataBlob,
        ) -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LocalFree(h_mem: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
    }

    pub(super) fn protect(plain: &[u8], entropy: &[u8]) -> Result<Vec<u8>, String> {
        let mut out_blob = DataBlob {
            cb_data: 0,
            pb_data: ptr::null_mut(),
        };
        let in_blob = DataBlob {
            cb_data: u32::try_from(plain.len()).map_err(|_| "DPAPI input too large".to_owned())?,
            pb_data: plain.as_ptr().cast_mut(),
        };
        let entropy_blob = DataBlob {
            cb_data: u32::try_from(entropy.len())
                .map_err(|_| "DPAPI entropy too large".to_owned())?,
            pb_data: entropy.as_ptr().cast_mut(),
        };
        let ok = unsafe {
            CryptProtectData(
                &in_blob,
                ptr::null(),
                &entropy_blob,
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out_blob,
            )
        };
        if ok == 0 || out_blob.pb_data.is_null() {
            return Err(format!(
                "CryptProtectData 失败：{}",
                std::io::Error::last_os_error()
            ));
        }
        let bytes =
            unsafe { std::slice::from_raw_parts(out_blob.pb_data, out_blob.cb_data as usize) }
                .to_vec();
        unsafe {
            LocalFree(out_blob.pb_data.cast());
        }
        Ok(bytes)
    }

    pub(super) fn unprotect(cipher: &[u8], entropy: &[u8]) -> Result<Vec<u8>, String> {
        let mut out_blob = DataBlob {
            cb_data: 0,
            pb_data: ptr::null_mut(),
        };
        let in_blob = DataBlob {
            cb_data: u32::try_from(cipher.len()).map_err(|_| "DPAPI blob too large".to_owned())?,
            pb_data: cipher.as_ptr().cast_mut(),
        };
        let entropy_blob = DataBlob {
            cb_data: u32::try_from(entropy.len())
                .map_err(|_| "DPAPI entropy too large".to_owned())?,
            pb_data: entropy.as_ptr().cast_mut(),
        };
        let ok = unsafe {
            CryptUnprotectData(
                &in_blob,
                ptr::null_mut(),
                &entropy_blob,
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out_blob,
            )
        };
        if ok == 0 || out_blob.pb_data.is_null() {
            return Err(format!(
                "CryptUnprotectData 失败：{}",
                std::io::Error::last_os_error()
            ));
        }
        let bytes =
            unsafe { std::slice::from_raw_parts(out_blob.pb_data, out_blob.cb_data as usize) }
                .to_vec();
        unsafe {
            LocalFree(out_blob.pb_data.cast());
        }
        Ok(bytes)
    }
}

struct SessionCipher {
    key: aead::LessSafeKey,
    wrapped_dek: Vec<u8>,
}

#[cfg(windows)]
fn session_cipher() -> Option<Arc<SessionCipher>> {
    static CIPHER: Mutex<Option<Arc<SessionCipher>>> = Mutex::new(None);
    let mut guard = CIPHER.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(cached) = guard.as_ref() {
        return Some(Arc::clone(cached));
    }
    let rng = SystemRandom::new();
    let mut key_bytes = [0u8; 32];
    if rng.fill(&mut key_bytes).is_err() {
        return None;
    }
    let wrapped_dek = match dpapi::protect(&key_bytes, DPAPI_ENTROPY) {
        Ok(blob) => blob,
        Err(err) => {
            log::error!("DPAPI 加密主密钥失败：{err}");
            zero_bytes(&mut key_bytes);
            return None;
        }
    };
    let unbound = aead::UnboundKey::new(&aead::AES_256_GCM, &key_bytes).ok();
    zero_bytes(&mut key_bytes);
    let key = aead::LessSafeKey::new(unbound?);
    let cipher = Arc::new(SessionCipher { key, wrapped_dek });
    *guard = Some(Arc::clone(&cipher));
    Some(cipher)
}

#[cfg(not(windows))]
fn non_windows_key_path() -> Option<std::path::PathBuf> {
    #[cfg(target_os = "macos")]
    let base = std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .map(|h| h.join("Library").join("Application Support"));
    #[cfg(not(target_os = "macos"))]
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .map(std::path::PathBuf::from)
                .map(|h| h.join(".local").join("share"))
        });
    base.map(|dir| dir.join("com.xcmm.wonton").join("master.key"))
}

#[cfg(not(windows))]
fn load_or_create_non_windows_key() -> Option<[u8; 32]> {
    let path = non_windows_key_path()?;
    match std::fs::read(&path) {
        Ok(bytes) if bytes.len() == 32 => {
            let mut out = [0u8; 32];
            out.copy_from_slice(&bytes);
            return Some(out);
        }
        Ok(bytes) => {
            log::error!(
                "主密钥文件 {} 长度无效（{} 字节）",
                path.display(),
                bytes.len()
            );
            return None;
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => {
            log::error!("读取主密钥文件 {} 失败：{err}", path.display());
            return None;
        }
    }
    let parent = path.parent()?;
    if let Err(err) = std::fs::create_dir_all(parent) {
        log::error!("创建主密钥目录 {} 失败：{err}", parent.display());
        return None;
    }
    let mut generated = [0u8; 32];
    if SystemRandom::new().fill(&mut generated).is_err() {
        return None;
    }
    let tmp_path = parent.join(format!("master.key.tmp.{}", std::process::id()));
    let write_res = (|| -> std::io::Result<()> {
        use std::io::Write;
        #[cfg(unix)]
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        #[cfg(unix)]
        let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        opts.mode(0o600);
        let mut file = opts.open(&tmp_path)?;
        file.write_all(&generated)?;
        file.sync_all()?;
        #[cfg(unix)]
        let _ = std::fs::set_permissions(&tmp_path, std::fs::Permissions::from_mode(0o600));
        std::fs::rename(&tmp_path, &path)?;
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = std::fs::remove_file(&tmp_path);
        zero_bytes(&mut generated);
        log::error!("原子写入主密钥文件 {} 失败：{err}", path.display());
        return None;
    }
    Some(generated)
}

#[cfg(not(windows))]
fn session_cipher() -> Option<Arc<SessionCipher>> {
    static CIPHER: Mutex<Option<Arc<SessionCipher>>> = Mutex::new(None);
    let mut guard = CIPHER.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(cached) = guard.as_ref() {
        return Some(Arc::clone(cached));
    }
    let mut key_bytes = load_or_create_non_windows_key()?;
    let unbound = aead::UnboundKey::new(&aead::AES_256_GCM, &key_bytes).ok();
    zero_bytes(&mut key_bytes);
    let key = aead::LessSafeKey::new(unbound?);
    let cipher = Arc::new(SessionCipher {
        key,
        wrapped_dek: Vec::new(),
    });
    *guard = Some(Arc::clone(&cipher));
    Some(cipher)
}

fn legacy_v1_key() -> Option<&'static aead::LessSafeKey> {
    static KEY: OnceLock<Option<aead::LessSafeKey>> = OnceLock::new();
    KEY.get_or_init(|| {
        let salt = hkdf::Salt::new(hkdf::HKDF_SHA256, b"com.xcmm.wonton.storage.salt.v1");
        let prk = salt.extract(b"wonton.local.storage.master.v1");
        let info = [STORAGE_KEY.as_bytes()];
        let okm = prk.expand(&info, &aead::AES_256_GCM).ok()?;
        let mut key_bytes = [0u8; 32];
        okm.fill(&mut key_bytes).ok()?;
        let unbound = aead::UnboundKey::new(&aead::AES_256_GCM, &key_bytes).ok()?;
        zero_bytes(&mut key_bytes);
        Some(aead::LessSafeKey::new(unbound))
    })
    .as_ref()
}

/// Encrypts serialized state with AES-256-GCM using a DPAPI-protected random DEK (v2).
pub(super) fn encode_storage(json: &str) -> Option<String> {
    let cipher = session_cipher()?;
    let wrapped_len = u16::try_from(cipher.wrapped_dek.len()).ok()?;
    let rng = SystemRandom::new();
    let mut nonce_bytes = [0u8; aead::NONCE_LEN];
    rng.fill(&mut nonce_bytes).ok()?;
    let nonce = aead::Nonce::assume_unique_for_key(nonce_bytes);

    let header_len = 2 + cipher.wrapped_dek.len() + aead::NONCE_LEN;
    let mut buf = Vec::with_capacity(header_len + json.len() + aead::AES_256_GCM.tag_len());
    buf.extend_from_slice(&wrapped_len.to_be_bytes());
    buf.extend_from_slice(&cipher.wrapped_dek);
    buf.extend_from_slice(&nonce_bytes);
    buf.extend_from_slice(json.as_bytes());
    let tag = cipher
        .key
        .seal_in_place_separate_tag(nonce, aead::Aad::from(V2_AAD), &mut buf[header_len..])
        .ok()?;
    buf.extend_from_slice(tag.as_ref());

    let encoded = base64::engine::general_purpose::STANDARD.encode(buf);
    Some(format!("{ENCRYPTED_PREFIX_V2}{encoded}"))
}

#[cfg(test)]
pub(super) fn encode_legacy_v1_for_test(json: &str) -> Option<String> {
    let key = legacy_v1_key()?;
    let rng = SystemRandom::new();
    let mut nonce_bytes = [0u8; aead::NONCE_LEN];
    rng.fill(&mut nonce_bytes).ok()?;
    let nonce = aead::Nonce::assume_unique_for_key(nonce_bytes);

    let mut buf = Vec::with_capacity(aead::NONCE_LEN + json.len() + aead::AES_256_GCM.tag_len());
    buf.extend_from_slice(&nonce_bytes);
    buf.extend_from_slice(json.as_bytes());
    let tag = key
        .seal_in_place_separate_tag(
            nonce,
            aead::Aad::from(STORAGE_KEY.as_bytes()),
            &mut buf[aead::NONCE_LEN..],
        )
        .ok()?;
    buf.extend_from_slice(tag.as_ref());
    let encoded = base64::engine::general_purpose::STANDARD.encode(buf);
    Some(format!("{ENCRYPTED_PREFIX_V1}{encoded}"))
}

fn decode_v2(encoded: &str) -> Option<String> {
    let mut payload = base64::engine::general_purpose::STANDARD
        .decode(encoded.trim())
        .ok()?;
    if payload.len() < 2 + aead::NONCE_LEN + aead::AES_256_GCM.tag_len() {
        return None;
    }
    let wrapped_len = u16::from_be_bytes([payload[0], payload[1]]) as usize;
    let dek_end = 2usize.checked_add(wrapped_len)?;
    if payload.len() < dek_end + aead::NONCE_LEN + aead::AES_256_GCM.tag_len() {
        return None;
    }

    #[cfg(windows)]
    let local_key = {
        if wrapped_len == 0 {
            return None;
        }
        let mut dek_bytes = dpapi::unprotect(&payload[2..dek_end], DPAPI_ENTROPY).ok()?;
        if dek_bytes.len() != 32 {
            zero_bytes(&mut dek_bytes);
            return None;
        }
        let unbound = aead::UnboundKey::new(&aead::AES_256_GCM, &dek_bytes).ok();
        zero_bytes(&mut dek_bytes);
        aead::LessSafeKey::new(unbound?)
    };

    #[cfg(not(windows))]
    let non_win_cipher = {
        if wrapped_len != 0 {
            return None;
        }
        session_cipher()?
    };
    #[cfg(not(windows))]
    let key_ref = &non_win_cipher.key;
    #[cfg(windows)]
    let key_ref = &local_key;

    let body = &mut payload[dek_end..];
    let (nonce_bytes, cipher_and_tag) = body.split_at_mut(aead::NONCE_LEN);
    let nonce = aead::Nonce::try_assume_unique_for_key(nonce_bytes).ok()?;
    let plain = key_ref
        .open_in_place(nonce, aead::Aad::from(V2_AAD), cipher_and_tag)
        .ok()?;
    String::from_utf8(plain.to_vec()).ok()
}

fn decode_v1(encoded: &str) -> Option<String> {
    let mut payload = base64::engine::general_purpose::STANDARD
        .decode(encoded.trim())
        .ok()?;
    if payload.len() < aead::NONCE_LEN + aead::AES_256_GCM.tag_len() {
        return None;
    }
    let key = legacy_v1_key()?;
    let (nonce_bytes, cipher_and_tag) = payload.split_at_mut(aead::NONCE_LEN);
    let nonce = aead::Nonce::try_assume_unique_for_key(nonce_bytes).ok()?;
    let plain = key
        .open_in_place(
            nonce,
            aead::Aad::from(STORAGE_KEY.as_bytes()),
            cipher_and_tag,
        )
        .ok()?;
    String::from_utf8(plain.to_vec()).ok()
}

/// Decrypts v2 DPAPI-protected AES-256-GCM state or legacy v1 state (flagging migration).
pub(super) fn decode_storage_with_migration(raw: &str) -> Option<DecodedStorage> {
    if let Some(encoded) = raw.strip_prefix(ENCRYPTED_PREFIX_V2) {
        return decode_v2(encoded).map(|json| DecodedStorage {
            json,
            needs_migration: false,
        });
    }
    if let Some(encoded) = raw.strip_prefix(ENCRYPTED_PREFIX_V1) {
        return decode_v1(encoded).map(|json| DecodedStorage {
            json,
            needs_migration: true,
        });
    }
    None
}

#[cfg(test)]
pub(super) fn decode_storage(raw: &str) -> Option<String> {
    decode_storage_with_migration(raw).map(|decoded| decoded.json)
}

//! Spawning Antigravity GUI and CLI processes without shell injection and
//! terminating stale GUI processes before credential injection.

use std::path::{Path, PathBuf};
use std::process::Command;

use super::config::{
    apply_proxy_env, build_gui_args, has_unsafe_shell_metachars, is_batch_script, validate_cmd_arg,
    validate_launch_arg,
};
#[cfg(windows)]
use super::credentials::{
    restore_windows_keyring, snapshot_windows_keyring, validate_keyring_payload_size,
    write_windows_keyring,
};
use super::credentials::{write_file_credentials, write_restricted_file};
use super::detect::{detect_target_for, home_dir};
use super::{LaunchArgsConfig, LaunchOutcome, LaunchTarget, ProxyConfig, SwitchCredentials};
#[cfg(test)]
pub(super) use crate::localdb::restore_vscdb_backup;

/// Starts the specified Antigravity client (`Classic`, `Ide`, or `Cli`) behind
/// `proxy` with optional custom `launch_args`, without altering account credentials.
/// Closes stale GUI instances of `target` first so single-instance forwarding
/// cannot silently drop the new proxy flags or environment variables.
pub fn launch_target(
    target: LaunchTarget,
    proxy: &ProxyConfig,
    launch_args: &LaunchArgsConfig,
) -> Result<u32, String> {
    proxy.validate()?;
    let extra_args = launch_args.validate_target(target)?;
    match target {
        LaunchTarget::Classic => {
            let exe = detect_target_for(LaunchTarget::Classic).ok_or_else(|| {
                "没有找到 Antigravity.exe，请确认已安装或已改到默认目录".to_owned()
            })?;
            #[cfg(windows)]
            close_processes_matching_exe(&exe)?;
            spawn_gui(&exe, proxy, &extra_args)
        }
        LaunchTarget::Ide => {
            let exe = detect_target_for(LaunchTarget::Ide)
                .ok_or_else(|| "没有找到 Antigravity IDE，请确认已安装".to_owned())?;
            #[cfg(windows)]
            close_processes_matching_exe(&exe)?;
            spawn_gui(&exe, proxy, &extra_args)
        }
        LaunchTarget::Cli => {
            let exe = detect_target_for(LaunchTarget::Cli)
                .ok_or_else(|| "没有找到 agy.exe，请确认已安装 Antigravity CLI".to_owned())?;
            spawn_cli_console(&exe, proxy, &extra_args)
        }
    }
}

/// Writes `creds` for `target`, closes any stale GUI instance of `target`,
/// and launches it behind `proxy` with optional custom `launch_args`.
pub fn switch_and_launch(
    target: LaunchTarget,
    proxy: &ProxyConfig,
    launch_args: &LaunchArgsConfig,
    creds: &SwitchCredentials,
) -> Result<LaunchOutcome, String> {
    proxy.validate()?;
    let extra_args = launch_args.validate_target(target)?;
    match target {
        LaunchTarget::Classic | LaunchTarget::Ide => {
            let exe = detect_target_for(target).ok_or_else(|| {
                if target == LaunchTarget::Ide {
                    "没有找到 Antigravity IDE，请确认已安装".to_owned()
                } else {
                    "没有找到 Antigravity.exe，请确认已安装".to_owned()
                }
            })?;
            // Validate and snapshot credentials before closing the running client.
            #[cfg(windows)]
            validate_keyring_payload_size(creds)?;
            let file_backups = snapshot_gemini_credential_files(false)?;
            #[cfg(windows)]
            let keyring_backup = snapshot_windows_keyring()?;

            #[cfg(windows)]
            close_processes_matching_exe(&exe)?;

            if let Err(err) = write_file_credentials(creds, false) {
                restore_gemini_credential_files(&file_backups);
                return Err(err);
            }

            let injected_db = if let Some(db_path) =
                crate::localdb::find_db_for(target == LaunchTarget::Ide, Some(&exe))
            {
                let expiry_secs = creds.expires_at_ms / 1000;
                if let Err(err) = crate::localdb::inject_credentials(
                    &db_path,
                    &creds.email,
                    &creds.access_token,
                    &creds.refresh_token,
                    expiry_secs,
                ) {
                    restore_gemini_credential_files(&file_backups);
                    return Err(err);
                }
                Some(db_path)
            } else {
                None
            };

            #[cfg(windows)]
            if let Err(err) = write_windows_keyring(creds) {
                restore_windows_keyring(&keyring_backup);
                if let Some(ref db_path) = injected_db {
                    crate::localdb::restore_vscdb_backup(db_path);
                }
                restore_gemini_credential_files(&file_backups);
                return Err(err);
            }

            match spawn_gui(&exe, proxy, &extra_args) {
                Ok(pid) => {
                    if let Some(ref db_path) = injected_db {
                        crate::localdb::remove_vscdb_backup(db_path);
                    }
                    Ok(LaunchOutcome::Started { pid })
                }
                Err(err) => {
                    #[cfg(windows)]
                    restore_windows_keyring(&keyring_backup);
                    if let Some(ref db_path) = injected_db {
                        crate::localdb::restore_vscdb_backup(db_path);
                    }
                    restore_gemini_credential_files(&file_backups);
                    Err(err)
                }
            }
        }
        LaunchTarget::Cli => {
            let file_backups = snapshot_gemini_credential_files(true)?;
            #[cfg(windows)]
            let keyring_backup = snapshot_windows_keyring()?;

            if let Err(err) = write_file_credentials(creds, true) {
                restore_gemini_credential_files(&file_backups);
                return Err(err);
            }

            #[cfg(windows)]
            if let Err(err) = write_windows_keyring(creds) {
                restore_windows_keyring(&keyring_backup);
                restore_gemini_credential_files(&file_backups);
                return Err(err);
            }

            if let Some(cli) = detect_target_for(LaunchTarget::Cli) {
                match spawn_cli_console(&cli, proxy, &extra_args) {
                    Ok(pid) => Ok(LaunchOutcome::Started { pid }),
                    Err(err) => {
                        #[cfg(windows)]
                        restore_windows_keyring(&keyring_backup);
                        restore_gemini_credential_files(&file_backups);
                        Err(err)
                    }
                }
            } else {
                Ok(LaunchOutcome::CredentialsOnly)
            }
        }
    }
}

type CredentialFileBackup = (PathBuf, Option<Vec<u8>>);

fn snapshot_gemini_credential_files(
    include_cli: bool,
) -> Result<Vec<CredentialFileBackup>, String> {
    let home = home_dir().ok_or_else(|| "无法定位用户主目录".to_owned())?;
    snapshot_gemini_credential_files_in_dir(&home.join(".gemini"), include_cli)
}

pub(super) fn snapshot_gemini_credential_files_in_dir(
    gemini_dir: &Path,
    include_cli: bool,
) -> Result<Vec<CredentialFileBackup>, String> {
    let mut paths = vec![
        gemini_dir.join("jetski-standalone-oauth-token"),
        gemini_dir.join("oauth_creds.json"),
        gemini_dir.join("google_accounts.json"),
        gemini_dir.join("antigravity-unified-session"),
    ];
    if include_cli {
        paths.push(
            gemini_dir
                .join("antigravity-cli")
                .join("antigravity-oauth-token"),
        );
    }

    let mut backups = Vec::with_capacity(paths.len());
    for path in paths {
        match std::fs::read(&path) {
            Ok(bytes) => backups.push((path, Some(bytes))),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => backups.push((path, None)),
            Err(err) => {
                return Err(format!("读取现有凭据文件 {} 失败：{err}", path.display()));
            }
        }
    }
    Ok(backups)
}

pub(super) fn restore_gemini_credential_files(backups: &[CredentialFileBackup]) {
    for (path, prev) in backups {
        match prev {
            Some(bytes) => {
                if let Some(parent) = path.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                if let Err(err) = write_restricted_file(path, bytes) {
                    log::warn!("回滚凭据文件 {} 失败：{err}", path.display());
                }
            }
            None => {
                if let Err(err) = std::fs::remove_file(path)
                    && err.kind() != std::io::ErrorKind::NotFound
                {
                    log::warn!("清理新增凭据文件 {} 失败：{err}", path.display());
                }
            }
        }
    }
}

fn spawn_gui(target: &Path, proxy: &ProxyConfig, extra_args: &[String]) -> Result<u32, String> {
    let directory = target.parent().map(PathBuf::from).unwrap_or_default();
    let mut command = Command::new(target);
    command
        .args(build_gui_args(proxy, extra_args))
        .current_dir(directory);
    apply_proxy_env(&mut command, proxy);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Its own process group: closing this app does not close the client.
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        command.creation_flags(CREATE_NEW_PROCESS_GROUP);
    }
    command
        .spawn()
        .map(|child| child.id())
        .map_err(|e| format!("启动失败：{e}"))
}

pub(super) fn validate_cli_invocation(cli: &Path, extra_args: &[String]) -> Result<(), String> {
    if !cli.is_file() {
        return Err(format!("CLI 可执行文件不存在：{}", cli.display()));
    }
    let path_str = cli.to_string_lossy();
    if has_unsafe_shell_metachars(&path_str) {
        return Err("CLI 路径包含不安全字符".to_owned());
    }
    let batch = is_batch_script(cli);
    if batch && path_str.chars().any(|ch| matches!(ch, '!' | '"')) {
        return Err("CLI 批处理路径包含不安全字符".to_owned());
    }
    for arg in extra_args {
        if batch {
            validate_cmd_arg(arg)?;
        } else {
            validate_launch_arg(arg)?;
        }
    }
    Ok(())
}

fn spawn_cli_console(
    cli: &Path,
    proxy: &ProxyConfig,
    extra_args: &[String],
) -> Result<u32, String> {
    validate_cli_invocation(cli, extra_args)?;
    let directory =
        home_dir().unwrap_or_else(|| cli.parent().map(PathBuf::from).unwrap_or_default());
    let mut command = Command::new(cli);
    command.args(extra_args).current_dir(directory);
    apply_proxy_env(&mut command, proxy);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
        command.creation_flags(CREATE_NEW_CONSOLE);
    }
    command
        .spawn()
        .map(|child| child.id())
        .map_err(|e| format!("启动 CLI 失败：{e}"))
}

fn normalize_exe_path(path: &Path) -> String {
    let canonical = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    canonical
        .to_string_lossy()
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_ascii_lowercase()
}

/// Returns `true` when `candidate_exe` is either `target_exe` itself or a
/// helper executable inside `target_exe`'s `<install_dir>/resources/bin/`
/// directory (e.g., `language_server.exe`, `agy-desktop-helper.exe`, `agy-desktop-rtc.exe`).
pub(super) fn should_terminate_process(candidate_exe: &Path, target_exe: &Path) -> bool {
    let candidate_norm = normalize_exe_path(candidate_exe);
    let target_norm = normalize_exe_path(target_exe);
    if candidate_norm == target_norm {
        return true;
    }
    let Some(parent) = target_exe.parent() else {
        return false;
    };
    let parent_norm = normalize_exe_path(parent);
    if parent_norm.is_empty() || parent_norm.ends_with(':') {
        return false;
    }
    let bin_prefix = format!("{parent_norm}/resources/bin/");
    candidate_norm.starts_with(&bin_prefix)
}

#[cfg(windows)]
fn system32_taskkill_path() -> PathBuf {
    let sys_root = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    sys_root.join("System32").join("taskkill.exe")
}

#[cfg(windows)]
fn close_processes_matching_exe(target_exe: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;

    const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const INVALID_HANDLE: isize = -1;
    const GRACEFUL_WAIT: std::time::Duration = std::time::Duration::from_millis(1500);
    const FORCE_WAIT: std::time::Duration = std::time::Duration::from_millis(2000);
    const POLL_INTERVAL: std::time::Duration = std::time::Duration::from_millis(50);

    #[repr(C)]
    struct ProcessEntry32W {
        dw_size: u32,
        cnt_usage: u32,
        th32_process_id: u32,
        th32_default_heap_id: usize,
        th32_module_id: u32,
        cnt_threads: u32,
        th32_parent_process_id: u32,
        pc_pri_class_base: i32,
        dw_flags: u32,
        sz_exe_file: [u16; 260],
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> isize;
        fn Process32FirstW(snapshot: isize, entry: *mut ProcessEntry32W) -> i32;
        fn Process32NextW(snapshot: isize, entry: *mut ProcessEntry32W) -> i32;
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> isize;
        fn QueryFullProcessImageNameW(
            process: isize,
            flags: u32,
            exe_name: *mut u16,
            size: *mut u32,
        ) -> i32;
        fn CloseHandle(handle: isize) -> i32;
    }

    let self_pid = std::process::id();
    let find_matching_pids = || -> Vec<u32> {
        let mut matching_pids = Vec::new();
        unsafe {
            let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snapshot == 0 || snapshot == INVALID_HANDLE {
                return matching_pids;
            }
            let mut entry = ProcessEntry32W {
                dw_size: std::mem::size_of::<ProcessEntry32W>() as u32,
                cnt_usage: 0,
                th32_process_id: 0,
                th32_default_heap_id: 0,
                th32_module_id: 0,
                cnt_threads: 0,
                th32_parent_process_id: 0,
                pc_pri_class_base: 0,
                dw_flags: 0,
                sz_exe_file: [0; 260],
            };
            if Process32FirstW(snapshot, &mut entry) != 0 {
                loop {
                    let pid = entry.th32_process_id;
                    if pid != 0 && pid != self_pid {
                        let proc_handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
                        if proc_handle != 0 {
                            let mut buf = [0u16; 1024];
                            let mut len = buf.len() as u32;
                            if QueryFullProcessImageNameW(
                                proc_handle,
                                0,
                                buf.as_mut_ptr(),
                                &mut len,
                            ) != 0
                            {
                                let full_path = String::from_utf16_lossy(&buf[..len as usize]);
                                if should_terminate_process(Path::new(&full_path), target_exe) {
                                    matching_pids.push(pid);
                                }
                            }
                            let _ = CloseHandle(proc_handle);
                        }
                    }
                    if Process32NextW(snapshot, &mut entry) == 0 {
                        break;
                    }
                }
            }
            let _ = CloseHandle(snapshot);
        }
        matching_pids
    };

    let matching_pids = find_matching_pids();
    if matching_pids.is_empty() {
        return Ok(());
    }
    let taskkill = system32_taskkill_path();
    // Attempt a graceful close first so the IDE can flush/save state before escalating to /F /T.
    for pid in &matching_pids {
        let _ = Command::new(&taskkill)
            .args(["/PID", &pid.to_string()])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
    }
    let graceful_started = std::time::Instant::now();
    while graceful_started.elapsed() < GRACEFUL_WAIT {
        if find_matching_pids().is_empty() {
            return Ok(());
        }
        std::thread::sleep(POLL_INTERVAL);
    }

    let remaining = find_matching_pids();
    if remaining.is_empty() {
        return Ok(());
    }
    for pid in &remaining {
        let _ = Command::new(&taskkill)
            .args(["/F", "/T", "/PID", &pid.to_string()])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
    }
    let force_started = std::time::Instant::now();
    while force_started.elapsed() < FORCE_WAIT {
        if find_matching_pids().is_empty() {
            return Ok(());
        }
        std::thread::sleep(POLL_INTERVAL);
    }
    let survivors = find_matching_pids();
    if survivors.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "无法关闭正在运行的 Antigravity 进程（PID {:?}），请先手动退出后再重试",
            survivors
        ))
    }
}

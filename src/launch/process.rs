//! Spawning Antigravity GUI and CLI processes without shell injection and
//! terminating stale GUI processes before credential injection.

use std::path::{Path, PathBuf};
use std::process::Command;

use super::config::{build_gui_args, env_vars, has_unsafe_shell_metachars, validate_launch_arg};
use super::credentials::write_file_credentials;
#[cfg(windows)]
use super::credentials::write_windows_keyring;
use super::detect::{detect_target_for, home_dir};
use super::{LaunchArgsConfig, LaunchOutcome, LaunchTarget, ProxyConfig, SwitchCredentials};

/// Starts the specified Antigravity client (`Classic`, `Ide`, or `Cli`) behind
/// `proxy` with optional custom `launch_args`, without altering account credentials.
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
            spawn_gui(&exe, proxy, &extra_args)
        }
        LaunchTarget::Ide => {
            let exe = detect_target_for(LaunchTarget::Ide)
                .ok_or_else(|| "没有找到 Antigravity IDE，请确认已安装".to_owned())?;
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
            #[cfg(windows)]
            close_processes_matching_exe(&exe);

            #[cfg(windows)]
            {
                write_windows_keyring(creds)?;
                if let Err(err) = write_file_credentials(creds, false) {
                    log::warn!("写入 .gemini 凭据文件失败（已写入系统凭据）：{err}");
                }
            }
            #[cfg(not(windows))]
            write_file_credentials(creds, false)?;

            if let Some(db_path) =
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
                    log::warn!("注入本地数据库失败（已回退至系统凭据）：{err}");
                }
            }
            let pid = spawn_gui(&exe, proxy, &extra_args)?;
            Ok(LaunchOutcome::Started { pid })
        }
        LaunchTarget::Cli => {
            #[cfg(windows)]
            write_windows_keyring(creds)?;
            write_file_credentials(creds, true)?;
            if let Some(cli) = detect_target_for(LaunchTarget::Cli) {
                let pid = spawn_cli_console(&cli, proxy, &extra_args)?;
                Ok(LaunchOutcome::Started { pid })
            } else {
                Ok(LaunchOutcome::CredentialsOnly)
            }
        }
    }
}

fn spawn_gui(target: &Path, proxy: &ProxyConfig, extra_args: &[String]) -> Result<u32, String> {
    let directory = target.parent().map(PathBuf::from).unwrap_or_default();
    let mut command = Command::new(target);
    command
        .args(build_gui_args(proxy, extra_args))
        .envs(env_vars(proxy))
        .current_dir(directory);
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
    for arg in extra_args {
        validate_launch_arg(arg)?;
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
    command
        .args(extra_args)
        .envs(env_vars(proxy))
        .current_dir(directory);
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

#[cfg(windows)]
fn close_processes_matching_exe(target_exe: &Path) {
    use std::os::windows::process::CommandExt;

    const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const INVALID_HANDLE: isize = -1;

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

    let Some(target_file) = target_exe.file_name().and_then(|s| s.to_str()) else {
        return;
    };
    let canonical_target = target_exe
        .canonicalize()
        .unwrap_or_else(|_| target_exe.to_path_buf())
        .to_string_lossy()
        .to_lowercase();
    let self_pid = std::process::id();
    let mut matching_pids = Vec::new();

    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == 0 || snapshot == INVALID_HANDLE {
            return;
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
                    let end = entry
                        .sz_exe_file
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(260);
                    let exe_name = String::from_utf16_lossy(&entry.sz_exe_file[..end]);
                    if exe_name.eq_ignore_ascii_case(target_file) {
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
                                let full_path =
                                    String::from_utf16_lossy(&buf[..len as usize]).to_lowercase();
                                let normalized = PathBuf::from(&full_path)
                                    .canonicalize()
                                    .map(|p| p.to_string_lossy().to_lowercase())
                                    .unwrap_or(full_path);
                                if normalized == canonical_target {
                                    matching_pids.push(pid);
                                }
                            }
                            let _ = CloseHandle(proc_handle);
                        }
                    }
                }
                if Process32NextW(snapshot, &mut entry) == 0 {
                    break;
                }
            }
        }
        let _ = CloseHandle(snapshot);
    }

    if matching_pids.is_empty() {
        return;
    }
    for pid in matching_pids {
        let _ = Command::new("taskkill")
            .args(["/F", "/T", "/PID", &pid.to_string()])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
    }
    std::thread::sleep(std::time::Duration::from_millis(300));
}

use std::path::Path;

use super::config::{PROXY_ENV_NAMES, apply_proxy_env, build_gui_args, chromium_args, env_vars};
use super::credentials::{
    build_keyring_json, clear_unified_session_flag, normalize_expiry_secs,
    unified_session_flag_path, write_file_credentials_to_dir,
};
use super::detect::is_ide_path;
use super::process::{
    restore_gemini_credential_files, restore_vscdb_backup, should_terminate_process,
    snapshot_gemini_credential_files_in_dir, validate_cli_invocation,
};
use super::*;

#[test]
fn builds_the_url_and_the_variables() {
    let proxy = ProxyConfig {
        enabled: true,
        protocol: "http".to_owned(),
        host: "127.0.0.1".to_owned(),
        port: 7890,
    };
    assert_eq!(proxy.url(), "http://127.0.0.1:7890");
    let vars = env_vars(&proxy);
    let get = |name: &str| {
        vars.iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    };
    assert_eq!(get("HTTPS_PROXY"), Some("http://127.0.0.1:7890"));
    assert_eq!(get("all_proxy"), Some("http://127.0.0.1:7890"));
    assert_eq!(get("NO_PROXY"), Some("localhost,127.0.0.1,::1"));
    assert_eq!(vars.len(), 8);

    let direct = ProxyConfig {
        enabled: false,
        ..proxy
    };
    assert!(env_vars(&direct).is_empty());
    assert!(chromium_args(&direct).is_empty());
}

#[test]
fn keeps_loopback_out_of_the_proxy() {
    let args = chromium_args(&ProxyConfig::default());
    assert_eq!(args[0], "--proxy-server=http://127.0.0.1:7890");
    assert!(args[1].contains("127.0.0.1"));
}

#[test]
fn rejects_an_unusable_proxy() {
    let mut proxy = ProxyConfig {
        host: "  ".to_owned(),
        ..ProxyConfig::default()
    };
    assert!(proxy.validate().is_err());
    proxy.enabled = false;
    assert!(proxy.validate().is_ok());
    assert!(proxy.validate_endpoint().is_err());
    proxy.enabled = true;
    proxy.host = "127.0.0.1".to_owned();
    proxy.protocol = "socks5".to_owned();
    assert!(proxy.validate().is_err());
    proxy.protocol = "http".to_owned();
    proxy.port = 0;
    assert!(proxy.validate().is_err());
    proxy.port = 7890;
    assert!(proxy.validate().is_ok());
}

#[test]
fn writes_credentials_with_cli_file_isolation_and_surfaces_errors() {
    let dir = std::env::temp_dir().join(format!("wonton_creds_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let creds = SwitchCredentials {
        email: "user@gmail.com".to_owned(),
        access_token: "ya29.test".to_owned(),
        refresh_token: "1//0gTEST".to_owned(),
        expires_at_ms: 1_800_000_000_000,
    };

    write_file_credentials_to_dir(&dir, &creds, false).expect("classic creds");
    assert!(dir.join("jetski-standalone-oauth-token").is_file());
    assert!(dir.join("oauth_creds.json").is_file());
    assert!(dir.join("google_accounts.json").is_file());
    assert!(
        !dir.join("antigravity-cli")
            .join("antigravity-oauth-token")
            .exists()
    );

    write_file_credentials_to_dir(&dir, &creds, true).expect("cli creds");
    let cli_raw =
        std::fs::read_to_string(dir.join("antigravity-cli").join("antigravity-oauth-token"))
            .expect("cli token");
    assert!(cli_raw.contains("\"id_token_email\":\"user@gmail.com\""));
    assert!(cli_raw.contains("\"refresh_token\":\"1//0gTEST\""));

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(dir.join("oauth_creds.json"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }

    let _ = std::fs::remove_dir_all(&dir);

    // Passing a regular file path as the target directory must surface an error rather than swallowing it.
    let blocking_file =
        std::env::temp_dir().join(format!("wonton_creds_file_{}", std::process::id()));
    std::fs::write(&blocking_file, b"not-a-dir").unwrap();
    assert!(write_file_credentials_to_dir(&blocking_file, &creds, true).is_err());
    let _ = std::fs::remove_file(&blocking_file);
}

#[test]
fn detects_ide_paths_without_false_positives_on_classic() {
    assert!(is_ide_path(Path::new(
        r"C:\Users\u\AppData\Local\Programs\Antigravity IDE\Antigravity IDE.exe"
    )));
    assert!(is_ide_path(Path::new(r"/usr/bin/antigravity-ide")));
    assert!(!is_ide_path(Path::new(
        r"C:\Users\u\AppData\Local\Programs\Antigravity\Antigravity.exe"
    )));
}

#[test]
fn default_launch_args_enable_remote_debugging_for_gui_targets_only() {
    let cfg = LaunchArgsConfig::default();
    assert_eq!(
        cfg.validate_target(LaunchTarget::Classic).unwrap(),
        vec!["--remote-debugging-port=0"]
    );
    assert_eq!(
        cfg.validate_target(LaunchTarget::Ide).unwrap(),
        vec!["--remote-debugging-port=0"]
    );
    assert!(cfg.validate_target(LaunchTarget::Cli).unwrap().is_empty());
    assert_eq!(cfg.enabled_summary(), vec!["经典版", "IDE"]);
}

#[test]
fn parses_launch_args_and_rejects_shell_metacharacters() {
    let parsed = parse_launch_args(
        "--remote-debugging-port=0\n--user-data-dir=\"C:\\Program Files (x86)\\Demo User\\Data\" '--lang=zh-CN' --proxy-bypass-list=localhost;127.0.0.1 --disable-gpu",
    )
    .expect("parsed args");
    assert_eq!(
        parsed,
        vec![
            "--remote-debugging-port=0",
            "--user-data-dir=C:\\Program Files (x86)\\Demo User\\Data",
            "--lang=zh-CN",
            "--proxy-bypass-list=localhost;127.0.0.1",
            "--disable-gpu",
        ]
    );
    assert!(parse_launch_args("   \n\t ").unwrap().is_empty());
    assert!(parse_launch_args("--user-data-dir=\"unclosed").is_err());

    for bad in [
        "--flag & calc.exe",
        "--flag | whoami",
        "--flag > out.txt",
        "--flag < in.txt",
        "--flag ^whoami",
        "--flag=%USERNAME%",
        "\"--flag&calc\"",
    ] {
        assert!(
            parse_launch_args(bad).is_err(),
            "expected shell metacharacter rejection for: {bad}"
        );
    }

    assert!(validate_cli_invocation(Path::new("nonexistent_agy.exe"), &[]).is_err());
}

#[test]
fn builds_gui_args_with_per_target_isolation_and_toggle() {
    let mut cfg = LaunchArgsConfig::default();
    cfg.classic.enabled = false;
    cfg.ide.args = "--remote-debugging-port=0\n--disable-gpu".to_owned();
    cfg.cli.enabled = true;
    cfg.cli.args = "--verbose".to_owned();

    let classic_extra = cfg.validate_target(LaunchTarget::Classic).unwrap();
    let ide_extra = cfg.validate_target(LaunchTarget::Ide).unwrap();
    let cli_extra = cfg.validate_target(LaunchTarget::Cli).unwrap();

    let proxy = ProxyConfig::default();
    assert_eq!(
        build_gui_args(&proxy, &classic_extra),
        vec![
            "--proxy-server=http://127.0.0.1:7890",
            "--proxy-bypass-list=localhost;127.0.0.1;[::1]",
        ]
    );
    assert_eq!(
        build_gui_args(&proxy, &ide_extra),
        vec![
            "--proxy-server=http://127.0.0.1:7890",
            "--proxy-bypass-list=localhost;127.0.0.1;[::1]",
            "--remote-debugging-port=0",
            "--disable-gpu",
        ]
    );
    assert_eq!(cli_extra, vec!["--verbose"]);

    assert_eq!(
        append_launch_arg_if_missing("--disable-gpu", "--remote-debugging-port=0"),
        "--disable-gpu\n--remote-debugging-port=0"
    );
    assert_eq!(
        append_launch_arg_if_missing("--remote-debugging-port=0", "--remote-debugging-port=0"),
        "--remote-debugging-port=0"
    );
}

#[test]
fn builds_legacy_keyring_payload_without_unified_flag() {
    let creds = SwitchCredentials {
        email: "user@gmail.com".to_owned(),
        access_token: "ya29.fresh".to_owned(),
        refresh_token: "1//0gFRESH".to_owned(),
        expires_at_ms: 1_800_000_000_000,
    };

    assert_eq!(normalize_expiry_secs(1_800_000_000_000), 1_800_000_000);
    assert_eq!(normalize_expiry_secs(1_800_000_000), 1_800_000_000);

    let legacy: serde_json::Value =
        serde_json::from_str(&build_keyring_json(&creds).expect("legacy json"))
            .expect("parse legacy");
    assert_eq!(legacy["auth_method"], "consumer");
    assert_eq!(legacy["id_token_email"], "user@gmail.com");
    assert_eq!(legacy["token"]["access_token"], "ya29.fresh");
    assert_eq!(legacy["token"]["refresh_token"], "1//0gFRESH");
    assert_eq!(legacy["token"]["token_type"], "Bearer");
    assert_eq!(legacy["token"]["expires_in"], 3599);
    assert!(legacy.get("unified").is_none());
}

#[test]
fn clears_unified_session_flag_idempotently() {
    let dir = std::env::temp_dir().join(format!("wonton_unified_flag_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    // Missing flag file is a clean no-op.
    clear_unified_session_flag(&dir).expect("absent flag");

    let flag = unified_session_flag_path(&dir);
    std::fs::write(&flag, b"").unwrap();
    assert!(flag.is_file());
    clear_unified_session_flag(&dir).expect("remove flag");
    assert!(!flag.exists());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn applies_and_clears_inherited_proxy_env_vars() {
    let key_matches = |key: &std::ffi::OsStr, target: &str| {
        if cfg!(windows) {
            key.to_string_lossy().eq_ignore_ascii_case(target)
        } else {
            key.to_string_lossy() == target
        }
    };
    let mut cmd_proxy = std::process::Command::new("dummy");
    apply_proxy_env(&mut cmd_proxy, &ProxyConfig::default());
    let enabled_envs: Vec<_> = cmd_proxy.get_envs().collect();
    for name in PROXY_ENV_NAMES {
        assert!(
            enabled_envs
                .iter()
                .any(|(k, v)| key_matches(k, name) && v.is_some()),
            "expected {name} to be set in proxy mode"
        );
    }

    let direct = ProxyConfig {
        enabled: false,
        ..ProxyConfig::default()
    };
    let mut cmd_direct = std::process::Command::new("dummy");
    apply_proxy_env(&mut cmd_direct, &direct);
    let direct_envs: Vec<_> = cmd_direct.get_envs().collect();
    for name in PROXY_ENV_NAMES {
        assert!(
            direct_envs
                .iter()
                .any(|(k, v)| key_matches(k, name) && v.is_none()),
            "expected {name} to be explicitly removed in direct mode"
        );
    }
}

#[test]
fn should_terminate_process_matches_target_and_own_resources_bin_only() {
    let classic = Path::new(r"C:\Users\u\AppData\Local\Programs\Antigravity\Antigravity.exe");
    assert!(should_terminate_process(
        Path::new(r"c:\users\u\appdata\local\programs\antigravity\antigravity.exe"),
        classic
    ));
    assert!(should_terminate_process(
        Path::new(
            r"C:\Users\u\AppData\Local\Programs\Antigravity\resources\bin\language_server.exe"
        ),
        classic
    ));
    assert!(should_terminate_process(
        Path::new(
            r"C:\Users\u\AppData\Local\Programs\Antigravity\resources\bin\agy-desktop-rtc.exe"
        ),
        classic
    ));
    assert!(!should_terminate_process(
        Path::new(
            r"C:\Users\u\AppData\Local\Programs\Antigravity IDE\resources\bin\language_server.exe"
        ),
        classic
    ));
    assert!(!should_terminate_process(
        Path::new(r"C:\Users\u\AppData\Local\Programs\Antigravity IDE\Antigravity IDE.exe"),
        classic
    ));
    assert!(!should_terminate_process(
        Path::new(r"C:\Windows\System32\notepad.exe"),
        classic
    ));
    assert!(!should_terminate_process(
        Path::new(r"C:\resources\bin\language_server.exe"),
        Path::new(r"C:\Antigravity.exe")
    ));
}

#[test]
fn snapshot_and_restore_gemini_credentials_preserves_files_and_rejects_read_errors() {
    let dir = std::env::temp_dir().join(format!("wonton_snap_creds_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let cli_dir = dir.join("antigravity-cli");
    std::fs::create_dir_all(&cli_dir).unwrap();

    let jetski = dir.join("jetski-standalone-oauth-token");
    let unified = dir.join("antigravity-unified-session");
    let cli_token = cli_dir.join("antigravity-oauth-token");
    let oauth_creds = dir.join("oauth_creds.json");

    std::fs::write(&jetski, b"old-jetski").unwrap();
    std::fs::write(&unified, b"old-unified").unwrap();
    std::fs::write(&cli_token, b"old-cli").unwrap();
    // Leave oauth_creds.json and google_accounts.json absent (NotFound -> None).

    let backups = snapshot_gemini_credential_files_in_dir(&dir, true).expect("snapshot");
    assert_eq!(backups.len(), 5);

    // Mutate existing files, delete unified session flag, and create a new file.
    std::fs::write(&jetski, b"new-jetski").unwrap();
    std::fs::remove_file(&unified).unwrap();
    std::fs::write(&cli_token, b"new-cli").unwrap();
    std::fs::write(&oauth_creds, b"created-oauth").unwrap();

    restore_gemini_credential_files(&backups);
    assert_eq!(std::fs::read(&jetski).unwrap(), b"old-jetski");
    assert_eq!(std::fs::read(&unified).unwrap(), b"old-unified");
    assert_eq!(std::fs::read(&cli_token).unwrap(), b"old-cli");
    assert!(
        !oauth_creds.exists(),
        "files absent at snapshot time must be removed on rollback"
    );

    // Non-NotFound read error (e.g. a directory at oauth_creds.json) must return Err
    // rather than mapping to None and deleting it on rollback.
    std::fs::create_dir_all(&oauth_creds).unwrap();
    let err = snapshot_gemini_credential_files_in_dir(&dir, false)
        .expect_err("non-NotFound read error must fail snapshot");
    assert!(err.contains("oauth_creds.json"), "unexpected err: {err}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn restore_vscdb_backup_restores_db_and_removes_stale_wal_and_shm_sidecars() {
    let dir = std::env::temp_dir().join(format!("wonton_vscdb_rollback_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let db_path = dir.join("state.vscdb");
    let backup_path = dir.join("state.vscdb.backup");
    let wal_path = dir.join("state.vscdb-wal");
    let shm_path = dir.join("state.vscdb-shm");

    std::fs::write(&backup_path, b"original-db-bytes").unwrap();
    std::fs::write(&db_path, b"modified-db-bytes").unwrap();
    std::fs::write(&wal_path, b"stale-wal").unwrap();
    std::fs::write(&shm_path, b"stale-shm").unwrap();

    restore_vscdb_backup(&db_path);

    assert_eq!(std::fs::read(&db_path).unwrap(), b"original-db-bytes");
    assert!(!wal_path.exists(), "stale -wal sidecar must be removed");
    assert!(!shm_path.exists(), "stale -shm sidecar must be removed");
    assert!(
        !backup_path.exists(),
        "backup must be removed after successful restore"
    );

    // When WAL/SHM existed at backup time, restore must bring them back verbatim.
    let wal_bak = dir.join("state.vscdb-wal.backup");
    let shm_bak = dir.join("state.vscdb-shm.backup");
    std::fs::write(&backup_path, b"orig-db").unwrap();
    std::fs::write(&wal_bak, b"orig-wal").unwrap();
    std::fs::write(&shm_bak, b"orig-shm").unwrap();
    std::fs::write(&db_path, b"dirty-db").unwrap();
    std::fs::write(&wal_path, b"dirty-wal").unwrap();
    std::fs::write(&shm_path, b"dirty-shm").unwrap();

    restore_vscdb_backup(&db_path);
    assert_eq!(std::fs::read(&db_path).unwrap(), b"orig-db");
    assert_eq!(std::fs::read(&wal_path).unwrap(), b"orig-wal");
    assert_eq!(std::fs::read(&shm_path).unwrap(), b"orig-shm");
    assert!(!backup_path.exists());
    assert!(!wal_bak.exists());
    assert!(!shm_bak.exists());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn rejects_invalid_proxy_hosts_and_redacts_display_url() {
    for bad_host in [
        "user:pass@127.0.0.1",
        "127.0.0.1@evil.com",
        "127.0.0.1/path",
        "127.0.0.1?q=1",
        "127.0.0.1#frag",
        r"127.0.0.1\evil",
        "127.0.0.1:8080",
        "::1",
        "bad host",
        "-bad.host",
        "bad-.host",
        "127.0.0.1\n",
    ] {
        let proxy = ProxyConfig {
            enabled: true,
            protocol: "http".to_owned(),
            host: bad_host.to_owned(),
            port: 7890,
        };
        assert!(
            proxy.validate_endpoint().is_err(),
            "expected proxy host rejection for {bad_host:?}"
        );
    }

    for ok_host in ["127.0.0.1", "localhost", "proxy.local", "[::1]"] {
        let proxy = ProxyConfig {
            enabled: true,
            protocol: "http".to_owned(),
            host: ok_host.to_owned(),
            port: 7890,
        };
        assert!(
            proxy.validate_endpoint().is_ok(),
            "expected valid proxy host for {ok_host:?}"
        );
    }

    let ipv6_raw = ProxyConfig {
        enabled: true,
        protocol: "http".to_owned(),
        host: "::1".to_owned(),
        port: 7890,
    };
    assert_eq!(ipv6_raw.url(), "http://[::1]:7890");

    let with_userinfo = ProxyConfig {
        enabled: true,
        protocol: "http".to_owned(),
        host: "alice:secret@127.0.0.1".to_owned(),
        port: 7890,
    };
    assert_eq!(with_userinfo.display_url(), "http://***@127.0.0.1:7890");
    assert!(!with_userinfo.display_url().contains("secret"));
}

#[test]
fn validates_credential_blob_size_limit() {
    use super::credentials::{CRED_MAX_CREDENTIAL_BLOB_SIZE, validate_credential_blob_size};

    assert!(validate_credential_blob_size(0).is_ok());
    assert!(validate_credential_blob_size(CRED_MAX_CREDENTIAL_BLOB_SIZE).is_ok());
    assert!(validate_credential_blob_size(CRED_MAX_CREDENTIAL_BLOB_SIZE + 1).is_err());
}

#[test]
fn rejects_batch_cli_metachars_and_prefers_exe_on_path() {
    let dir = std::env::temp_dir().join(format!("wonton_batch_cli_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let cmd_path = dir.join("agy.cmd");
    std::fs::write(&cmd_path, b"@echo off\r\n").unwrap();

    for bad in ["--x=!SECRET!", "--x=\"quoted\"", "--x=(a)"] {
        assert!(
            validate_cli_invocation(&cmd_path, &[bad.to_owned()]).is_err(),
            "expected .cmd rejection for {bad}"
        );
    }
    assert!(validate_cli_invocation(&cmd_path, &["--verbose".to_owned()]).is_ok());

    let dir2 = std::env::temp_dir().join(format!("wonton_batch_cli2_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir2);
    std::fs::create_dir_all(&dir2).unwrap();
    let exe_path = dir2.join("agy.exe");
    std::fs::write(&exe_path, b"stub").unwrap();
    let found = super::detect::find_in_dirs(
        &[dir.clone(), dir2.clone()],
        &["agy.exe", "agy.cmd", "agy"],
        |_| true,
    );
    assert_eq!(found.as_deref(), Some(exe_path.as_path()));

    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&dir2);
}

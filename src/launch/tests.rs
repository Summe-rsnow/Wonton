use std::path::Path;

use super::config::{PROXY_ENV_NAMES, apply_proxy_env, build_gui_args, chromium_args, env_vars};
use super::credentials::{
    build_keyring_json, clear_unified_session_flag, normalize_expiry_secs,
    unified_session_flag_path, write_file_credentials_to_dir,
};
use super::detect::is_ide_path;
use super::process::{should_terminate_process, validate_cli_invocation};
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

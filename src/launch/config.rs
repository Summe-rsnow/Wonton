//! Launch targets, proxy configuration, environment variables, and validated CLI argument parsing.

use serde::{Deserialize, Serialize};

/// Supported Antigravity clients that Wonton can switch accounts for and launch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchTarget {
    Classic,
    Ide,
    Cli,
}

impl LaunchTarget {
    pub fn label(self) -> &'static str {
        match self {
            Self::Classic => "Antigravity",
            Self::Ide => "Antigravity IDE",
            Self::Cli => "Antigravity CLI",
        }
    }
}

/// Default Chromium remote-debugging flag pre-populated for GUI clients.
pub const DEFAULT_GUI_LAUNCH_ARGS: &str = "--remote-debugging-port=0";

/// Per-client custom launch arguments configuration.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct TargetLaunchArgs {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub args: String,
}

impl TargetLaunchArgs {
    /// Default configuration for GUI clients (`Classic` and `Ide`): pre-filled
    /// and enabled with `--remote-debugging-port=0`.
    pub fn default_gui() -> Self {
        Self {
            enabled: true,
            args: DEFAULT_GUI_LAUNCH_ARGS.to_owned(),
        }
    }

    /// Parses the configured argument string into individual CLI tokens.
    pub fn parsed(&self) -> Result<Vec<String>, String> {
        parse_launch_args(&self.args)
    }

    /// Returns parsed arguments when enabled, or an empty list when disabled.
    pub fn active_args(&self) -> Result<Vec<String>, String> {
        if !self.enabled {
            return Ok(Vec::new());
        }
        self.parsed()
    }
}

fn default_gui_target_args() -> TargetLaunchArgs {
    TargetLaunchArgs::default_gui()
}

/// Independent launch argument settings for each Antigravity client target.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchArgsConfig {
    #[serde(default = "default_gui_target_args")]
    pub classic: TargetLaunchArgs,
    #[serde(default = "default_gui_target_args")]
    pub ide: TargetLaunchArgs,
    #[serde(default)]
    pub cli: TargetLaunchArgs,
}

impl Default for LaunchArgsConfig {
    fn default() -> Self {
        Self {
            classic: TargetLaunchArgs::default_gui(),
            ide: TargetLaunchArgs::default_gui(),
            cli: TargetLaunchArgs::default(),
        }
    }
}

impl LaunchArgsConfig {
    pub fn for_target(&self, target: LaunchTarget) -> &TargetLaunchArgs {
        match target {
            LaunchTarget::Classic => &self.classic,
            LaunchTarget::Ide => &self.ide,
            LaunchTarget::Cli => &self.cli,
        }
    }

    pub fn validate_target(&self, target: LaunchTarget) -> Result<Vec<String>, String> {
        self.for_target(target).active_args()
    }

    /// Human-readable short names of targets that currently have enabled, non-empty launch args.
    pub fn enabled_summary(&self) -> Vec<&'static str> {
        let mut active = Vec::new();
        for (target, name) in [
            (LaunchTarget::Classic, "经典版"),
            (LaunchTarget::Ide, "IDE"),
            (LaunchTarget::Cli, "CLI"),
        ] {
            let cfg = self.for_target(target);
            if cfg.enabled && !cfg.args.trim().is_empty() {
                active.push(name);
            }
        }
        active
    }
}

pub(super) fn has_unsafe_shell_metachars(text: &str) -> bool {
    text.chars()
        .any(|ch| matches!(ch, '&' | '|' | '<' | '>' | '^' | '%' | '\0' | '\r' | '\n'))
}

pub(super) fn validate_launch_arg(arg: &str) -> Result<(), String> {
    if has_unsafe_shell_metachars(arg) {
        return Err("启动参数包含不安全的命令行特殊字符（& | < > ^ %）".to_owned());
    }
    Ok(())
}

/// Splits a launch-argument string into individual arguments, supporting
/// whitespace/newline separators and single/double quoted segments while
/// rejecting unsafe shell metacharacters.
pub fn parse_launch_args(raw: &str) -> Result<Vec<String>, String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut in_token = false;
    let mut quote: Option<char> = None;
    let mut chars = raw.chars().peekable();

    while let Some(ch) = chars.next() {
        match quote {
            Some(q) => {
                if ch == q {
                    quote = None;
                } else if q == '"' && ch == '\\' && chars.peek() == Some(&'"') {
                    if let Some(escaped) = chars.next() {
                        current.push(escaped);
                    }
                } else {
                    current.push(ch);
                }
            }
            None => {
                if ch.is_whitespace() {
                    if in_token {
                        let token = std::mem::take(&mut current);
                        validate_launch_arg(&token)?;
                        args.push(token);
                        in_token = false;
                    }
                } else if ch == '"' || ch == '\'' {
                    quote = Some(ch);
                    in_token = true;
                } else {
                    current.push(ch);
                    in_token = true;
                }
            }
        }
    }

    if quote.is_some() {
        return Err("启动参数存在未闭合的引号".to_owned());
    }
    if in_token {
        validate_launch_arg(&current)?;
        args.push(current);
    }
    Ok(args)
}

/// Appends `arg` on a new line if not already present in `raw`.
pub fn append_launch_arg_if_missing(raw: &str, arg: &str) -> String {
    if let Ok(parsed) = parse_launch_args(raw)
        && parsed.iter().any(|existing| existing == arg)
    {
        return raw.to_owned();
    }
    let trimmed = raw.trim_end();
    if trimmed.is_empty() {
        arg.to_owned()
    } else {
        format!("{trimmed}\n{arg}")
    }
}

/// Refreshed credentials injected into client stores before launching.
#[derive(Debug, Clone)]
pub struct SwitchCredentials {
    pub email: String,
    pub access_token: String,
    pub refresh_token: String,
    pub expires_at_ms: i64,
}

/// Outcome of switching account credentials and launching a client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchOutcome {
    Started { pid: u32 },
    CredentialsOnly,
}

/// Where the HTTP proxy lives and how to speak to it.
#[derive(Debug, Clone, PartialEq)]
pub struct ProxyConfig {
    /// Whether Wonton and launched clients route traffic through this proxy.
    pub enabled: bool,
    /// Kept as `"http"` for saved-state compatibility.
    pub protocol: String,
    pub host: String,
    pub port: u16,
}

impl Default for ProxyConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            protocol: "http".to_owned(),
            host: "127.0.0.1".to_owned(),
            port: 7890,
        }
    }
}

impl ProxyConfig {
    /// `http://127.0.0.1:7890`.
    pub fn url(&self) -> String {
        format!("http://{}:{}", self.host, self.port)
    }

    /// Validates the proxy endpoint itself (used by the test button and when enabled).
    pub fn validate_endpoint(&self) -> Result<(), String> {
        if !self.protocol.is_empty() && self.protocol != "http" {
            return Err("仅支持 HTTP 代理".to_owned());
        }
        if self.host.trim().is_empty() {
            return Err("请填写主机地址".to_owned());
        }
        if self.host.contains(char::is_whitespace) {
            return Err("主机地址不能包含空格".to_owned());
        }
        if self.port == 0 {
            return Err("端口须在 1–65535 之间".to_owned());
        }
        Ok(())
    }

    /// Whether the proxy can be used as configured (direct mode always validates).
    pub fn validate(&self) -> Result<(), String> {
        if !self.enabled {
            return Ok(());
        }
        self.validate_endpoint()
    }
}

/// Proxy environment variable names injected for child processes and cleared in direct mode.
pub(super) const PROXY_ENV_NAMES: [&str; 8] = [
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "http_proxy",
    "https_proxy",
    "ALL_PROXY",
    "all_proxy",
    "NO_PROXY",
    "no_proxy",
];

/// The variables the app and its child processes inherit. Every value is
/// written twice: Go reads only the variables, and several Node libraries
/// read only the lowercase spelling. Empty when the proxy is disabled.
pub fn env_vars(proxy: &ProxyConfig) -> Vec<(String, String)> {
    if !proxy.enabled {
        return Vec::new();
    }
    let http = proxy.url();
    let no_proxy = "localhost,127.0.0.1,::1";
    [
        ("HTTP_PROXY", http.as_str()),
        ("HTTPS_PROXY", http.as_str()),
        ("http_proxy", http.as_str()),
        ("https_proxy", http.as_str()),
        ("ALL_PROXY", http.as_str()),
        ("all_proxy", http.as_str()),
        ("NO_PROXY", no_proxy),
        ("no_proxy", no_proxy),
    ]
    .iter()
    .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
    .collect()
}

/// Applies `proxy` environment variables to `command`, explicitly clearing
/// inherited proxy variables when direct mode (`!proxy.enabled`) is active.
pub(super) fn apply_proxy_env(command: &mut std::process::Command, proxy: &ProxyConfig) {
    if proxy.enabled {
        command.envs(env_vars(proxy));
    } else {
        for name in PROXY_ENV_NAMES {
            command.env_remove(name);
        }
    }
}

/// The Chromium flags: the browser layer does not read the variables.
/// Empty when the proxy is disabled.
///
/// Loopback stays direct on purpose: the client's own UI is served on
/// 127.0.0.1, and routing it through the proxy leaves a blank window.
pub fn chromium_args(proxy: &ProxyConfig) -> Vec<String> {
    if !proxy.enabled {
        return Vec::new();
    }
    vec![
        format!("--proxy-server={}", proxy.url()),
        "--proxy-bypass-list=localhost;127.0.0.1;[::1]".to_owned(),
    ]
}

/// Combines proxy-related Chromium flags with user-configured extra launch arguments.
pub fn build_gui_args(proxy: &ProxyConfig, extra_args: &[String]) -> Vec<String> {
    let mut args = chromium_args(proxy);
    args.extend(extra_args.iter().cloned());
    args
}

//! Starting Antigravity with a proxy that applies to its own process tree.
//!
//! The app is not one process: its requests come from `language_server`, which
//! is written in Go and reads only environment variables, so the system proxy
//! never reaches it. Environment variables are inherited at process creation,
//! so the launcher has to start the app itself.

mod config;
mod credentials;
mod detect;
mod process;
#[cfg(test)]
mod tests;

pub use config::{
    append_launch_arg_if_missing, parse_launch_args, LaunchArgsConfig, LaunchOutcome, LaunchTarget,
    ProxyConfig, SwitchCredentials, TargetLaunchArgs, DEFAULT_GUI_LAUNCH_ARGS,
};
pub use process::{launch_target, switch_and_launch};

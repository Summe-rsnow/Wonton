//! Detection of Antigravity Classic, IDE, and CLI executables and user home paths.

use std::path::{Path, PathBuf};

use super::LaunchTarget;

/// Resolves the executable path for `target` across standard Windows install directories and `PATH`.
pub fn detect_target_for(target: LaunchTarget) -> Option<PathBuf> {
    match target {
        LaunchTarget::Classic => find_gui_exe(
            &["Antigravity", "antigravity"],
            &["Antigravity.exe", "antigravity.exe"],
            false,
        ),
        LaunchTarget::Ide => find_gui_exe(
            &["Antigravity IDE", "antigravity-ide", "antigravity_ide"],
            &[
                "Antigravity IDE.exe",
                "antigravity-ide.exe",
                "antigravity_ide.exe",
                "Antigravity.exe",
            ],
            true,
        ),
        LaunchTarget::Cli => find_cli_exe(),
    }
}

pub(super) fn is_ide_path(path: &Path) -> bool {
    let lower = path.to_string_lossy().to_lowercase();
    [
        "antigravity ide",
        "antigravity-ide",
        "antigravity_ide",
        "antigravityide",
        "antigravity.ide",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
}

fn find_gui_exe(folders: &[&str], exes: &[&str], ide: bool) -> Option<PathBuf> {
    let mut roots = Vec::new();
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let local = PathBuf::from(local);
        roots.push(local.join("Programs"));
        roots.push(local);
    }
    for env_key in ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"] {
        if let Some(val) = std::env::var_os(env_key) {
            roots.push(PathBuf::from(val));
        }
    }
    for root in &roots {
        for folder in folders {
            for exe in exes {
                let candidate = root.join(folder).join(exe);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    find_in_path(exes, |p| ide || !is_ide_path(p))
}

fn find_cli_exe() -> Option<PathBuf> {
    let mut direct = Vec::new();
    if let Some(home) = home_dir() {
        let bin = home.join(".local").join("bin");
        direct.push(bin.join("agy.exe"));
        direct.push(bin.join("agy.cmd"));
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let programs = PathBuf::from(local).join("Programs");
        direct.push(programs.join("agy").join("agy.exe"));
        direct.push(programs.join("antigravity-cli").join("agy.exe"));
    }
    if let Some(found) = direct.into_iter().find(|p| p.is_file()) {
        return Some(found);
    }
    find_in_path(&["agy.exe", "agy.cmd", "agy"], |_| true)
}

fn find_in_path(names: &[&str], filter: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    let dirs: Vec<PathBuf> = std::env::split_paths(&path_var).collect();
    find_in_dirs(&dirs, names, filter)
}

pub(super) fn find_in_dirs(
    dirs: &[PathBuf],
    names: &[&str],
    filter: impl Fn(&Path) -> bool,
) -> Option<PathBuf> {
    for name in names {
        for dir in dirs {
            let candidate = dir.join(name);
            if candidate.is_file() && filter(&candidate) {
                return Some(candidate);
            }
        }
    }
    None
}

pub(super) fn home_dir() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
}

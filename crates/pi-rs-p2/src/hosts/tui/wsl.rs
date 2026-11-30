//! Unified WSL detection for the TUI launcher (`apps/p2/src/hosts/tui-wsl.ts`).
//!
//! Ensures keybindings (`windows_keys`) and clipboard paths agree on WSL even when shells are
//! started by a systemd user service without `WSL_DISTRO_NAME`, `WSL_INTEROP`, or `WSLENV`.

use std::collections::BTreeMap;

use pi_rs_p2_tui::KeyPlatform;

/// Canonical Node-compatible platform identifier expected by `pi_rs_p2_tui::builtin_keybindings`.
pub fn host_platform() -> &'static str {
    if cfg!(target_os = "macos") {
        "darwin"
    } else if cfg!(target_os = "windows") {
        "win32"
    } else {
        "linux"
    }
}

fn nonempty(env: &BTreeMap<String, String>, key: &str) -> bool {
    env.get(key).is_some_and(|v| !v.is_empty())
}

/// Returns whether this process runs inside Windows Subsystem for Linux, using `read_proc_version`
/// as the `/proc/version` reader when WSL environment variables are absent.
pub fn is_wsl_with_proc_version(
    platform: &str,
    env: &BTreeMap<String, String>,
    read_proc_version: impl FnOnce() -> Option<String>,
) -> bool {
    if platform != "linux" {
        return false;
    }
    if nonempty(env, "WSL_DISTRO_NAME") || nonempty(env, "WSL_INTEROP") || nonempty(env, "WSLENV") {
        return true;
    }
    let Some(version) = read_proc_version() else {
        return false;
    };
    let lower = version.to_ascii_lowercase();
    lower.contains("microsoft") || lower.contains("wsl")
}

/// Returns whether this process runs inside Windows Subsystem for Linux.
pub fn is_wsl(platform: &str, env: &BTreeMap<String, String>) -> bool {
    is_wsl_with_proc_version(platform, env, || {
        std::fs::read_to_string("/proc/version").ok()
    })
}

/// Returns whether Windows/WSL keybinding defaults should apply on `(platform, env)`.
pub fn windows_keys_with_proc_version(
    platform: &str,
    env: &BTreeMap<String, String>,
    read_proc_version: impl FnOnce() -> Option<String>,
) -> bool {
    matches!(platform, "win32" | "windows")
        || is_wsl_with_proc_version(platform, env, read_proc_version)
}

/// Returns whether Windows/WSL keybinding defaults should apply on `(platform, env)`.
pub fn windows_keys(platform: &str, env: &BTreeMap<String, String>) -> bool {
    matches!(platform, "win32" | "windows") || is_wsl(platform, env)
}

/// Computes `KeyPlatform` for `(platform, env)` with unified WSL detection.
pub fn key_platform_with_proc_version(
    platform: &str,
    env: &BTreeMap<String, String>,
    read_proc_version: impl FnOnce() -> Option<String>,
) -> KeyPlatform {
    let normalized = match platform {
        "macos" => "darwin",
        "windows" => "win32",
        other => other,
    };
    KeyPlatform {
        platform: normalized.to_owned(),
        windows_keys: windows_keys_with_proc_version(normalized, env, read_proc_version),
    }
}

/// Computes `KeyPlatform` for `(platform, env)` with unified WSL detection.
pub fn key_platform(platform: &str, env: &BTreeMap<String, String>) -> KeyPlatform {
    key_platform_with_proc_version(platform, env, || {
        std::fs::read_to_string("/proc/version").ok()
    })
}

/// Computes `KeyPlatform` for the current host process environment.
pub fn current_key_platform() -> KeyPlatform {
    let env: BTreeMap<String, String> = std::env::vars().collect();
    key_platform(host_platform(), &env)
}

//! WSL detection and path translation, ported from `utils/wsl.ts`.

use std::fs;

/// Whether this process runs inside Windows Subsystem for Linux.
///
/// The WSL variables are only set in shells started through `wsl.exe`. Processes started by a
/// systemd service (for example a terminal running as a user service) lack them, so
/// `/proc/version` is the fallback.
pub fn is_wsl() -> bool {
    is_wsl_for_platform(current_platform(), |key| std::env::var(key).ok())
}

/// Platform- and environment-injectable variant (reads `/proc/version` as fallback on Linux).
pub fn is_wsl_for_platform<F>(platform: &str, env: F) -> bool
where
    F: Fn(&str) -> Option<String>,
{
    is_wsl_from(platform, env, || fs::read_to_string("/proc/version").ok())
}

/// Environment-injectable variant for the current host OS.
pub fn is_wsl_with<F>(env: F) -> bool
where
    F: Fn(&str) -> Option<String>,
{
    is_wsl_for_platform(current_platform(), env)
}

/// Pure testable WSL check over platform (`"linux"`, `"win32"`, `"darwin"`, ...), environment
/// lookup, and lazy `/proc/version` content reader.
pub fn is_wsl_from<F, P>(platform: &str, env: F, read_proc_version: P) -> bool
where
    F: Fn(&str) -> Option<String>,
    P: FnOnce() -> Option<String>,
{
    if platform != "linux" {
        return false;
    }
    if has_non_empty(&env, "WSL_DISTRO_NAME")
        || has_non_empty(&env, "WSL_INTEROP")
        || has_non_empty(&env, "WSLENV")
    {
        return true;
    }
    read_proc_version().is_some_and(|release| proc_version_is_wsl(&release))
}

fn has_non_empty<F>(env: &F, key: &str) -> bool
where
    F: Fn(&str) -> Option<String>,
{
    env(key).is_some_and(|value| !value.is_empty())
}

fn current_platform() -> &'static str {
    if cfg!(target_os = "linux") {
        "linux"
    } else if cfg!(target_os = "windows") {
        "win32"
    } else if cfg!(target_os = "macos") {
        "darwin"
    } else {
        "other"
    }
}

/// Pure predicate over the contents of `/proc/version`.
pub fn proc_version_is_wsl(release: &str) -> bool {
    let lower = release.to_lowercase();
    lower.contains("microsoft") || lower.contains("wsl")
}

/// Translate a WSL `/mnt/<drive>/...` path to a Windows path (`C:\...`).
/// Paths outside `/mnt/<drive>` are left unchanged.
pub fn wsl_to_windows_path(path: &str) -> Option<String> {
    let rest = path.strip_prefix("/mnt/")?;
    let mut parts = rest.splitn(2, '/');
    let drive = parts.next()?;
    if drive.len() != 1 || !drive.bytes().next()?.is_ascii_alphabetic() {
        return None;
    }
    let suffix = parts.next().unwrap_or("");
    let windows = suffix.replace('/', "\\");
    if windows.is_empty() {
        Some(format!("{}:\\", drive.to_ascii_uppercase()))
    } else {
        Some(format!("{}:\\{windows}", drive.to_ascii_uppercase()))
    }
}

/// Translate a Windows drive path (`C:\foo\bar`) to its WSL `/mnt/c/foo/bar` form.
pub fn windows_to_wsl_path(path: &str) -> Option<String> {
    let bytes = path.as_bytes();
    if bytes.len() < 3 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' {
        return None;
    }
    if bytes[2] != b'\\' && bytes[2] != b'/' {
        return None;
    }
    let suffix = path[3..].replace('\\', "/");
    let drive = bytes[0].to_ascii_lowercase() as char;
    if suffix.is_empty() {
        Some(format!("/mnt/{drive}"))
    } else {
        Some(format!("/mnt/{drive}/{suffix}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    const WSL2_RELEASE: &str =
        "Linux version 6.6.87.2-microsoft-standard-WSL2 (root@...) #1 SMP PREEMPT_DYNAMIC";
    const LINUX_RELEASE: &str =
        "Linux version 6.8.0-45-generic (buildd@...) #45-Ubuntu SMP PREEMPT_DYNAMIC";

    #[test]
    fn env_markers_win_without_reading_proc() {
        for (key, value) in [
            ("WSL_DISTRO_NAME", "Ubuntu"),
            ("WSL_INTEROP", "/run/WSL/123_interop"),
            ("WSLENV", "WT_SESSION/u"),
        ] {
            let proc_read = Cell::new(false);
            let detected = is_wsl_from(
                "linux",
                |k| (k == key).then(|| value.to_string()),
                || {
                    proc_read.set(true);
                    Some(LINUX_RELEASE.to_string())
                },
            );
            assert!(detected, "expected {key} to detect WSL");
            assert!(
                !proc_read.get(),
                "expected {key} to avoid reading /proc/version"
            );
        }
    }

    #[test]
    fn proc_version_fallback_detects_wsl_without_env_vars() {
        let proc_read = Cell::new(false);
        assert!(is_wsl_from(
            "linux",
            |_| None,
            || {
                proc_read.set(true);
                Some(WSL2_RELEASE.to_string())
            },
        ));
        assert!(proc_read.get());

        assert!(!is_wsl_from(
            "linux",
            |_| None,
            || Some(LINUX_RELEASE.to_string()),
        ));
        assert!(!is_wsl_from("linux", |_| None, || None));
    }

    #[test]
    fn non_linux_platforms_never_report_wsl() {
        let proc_read = Cell::new(false);
        assert!(!is_wsl_from(
            "win32",
            |k| (k == "WSLENV").then(|| "WT_SESSION/u".to_string()),
            || {
                proc_read.set(true);
                Some(WSL2_RELEASE.to_string())
            },
        ));
        assert!(!is_wsl_from(
            "darwin",
            |k| (k == "WSL_DISTRO_NAME").then(|| "Ubuntu".to_string()),
            || {
                proc_read.set(true);
                Some(WSL2_RELEASE.to_string())
            },
        ));
        assert!(!proc_read.get());
    }

    #[test]
    fn proc_version_predicate_is_case_insensitive() {
        assert!(proc_version_is_wsl(
            "Linux version 5.15.0-Microsoft-standard-WSL2"
        ));
        assert!(proc_version_is_wsl("microsoft wsl"));
        assert!(!proc_version_is_wsl("Linux version 6.1.0-generic"));
    }

    #[test]
    fn wsl_to_windows_path_maps_drives() {
        assert_eq!(
            wsl_to_windows_path("/mnt/c/Users/pi/file.txt").as_deref(),
            Some("C:\\Users\\pi\\file.txt")
        );
        assert_eq!(wsl_to_windows_path("/mnt/d").as_deref(), Some("D:\\"));
        assert_eq!(wsl_to_windows_path("/home/pi"), None);
        assert_eq!(wsl_to_windows_path("/mnt/cc/x"), None);
    }

    #[test]
    fn windows_to_wsl_path_maps_drives() {
        assert_eq!(
            windows_to_wsl_path("C:\\Users\\pi\\file.txt").as_deref(),
            Some("/mnt/c/Users/pi/file.txt")
        );
        assert_eq!(windows_to_wsl_path("D:/x").as_deref(), Some("/mnt/d/x"));
        assert_eq!(windows_to_wsl_path("relative\\path"), None);
        assert_eq!(windows_to_wsl_path("CC:\\x"), None);
    }
}

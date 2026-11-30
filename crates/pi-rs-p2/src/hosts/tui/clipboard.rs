//! TUI host clipboard copy helpers (`apps/p2/src/hosts/tui-clipboard.ts`).
//! Emits OSC 52 for terminal clipboards and spawns platform clipboard tools (e.g., `wl-copy -t text/plain`),
//! with unified WSL `WT_SESSION` OSC 52 / `clip.exe` fallback.

use base64::{Engine, engine::general_purpose::STANDARD};
use std::{
    collections::BTreeMap,
    io::{Read, Write},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use super::wsl::{host_platform, is_wsl};

const OSC52_MAX_BYTES: usize = 75_000;
const CLIPBOARD_READ_TIMEOUT: Duration = Duration::from_secs(3);
const IMAGE_MIME_TYPES: &[&str] = &["image/png", "image/jpeg", "image/webp", "image/gif"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClipboardImage {
    pub bytes: Vec<u8>,
    pub mime_type: String,
}

impl ClipboardImage {
    pub fn file_extension(&self) -> &'static str {
        match self.mime_type.as_str() {
            "image/jpeg" => "jpg",
            "image/webp" => "webp",
            "image/gif" => "gif",
            _ => "png",
        }
    }
}

/// Detects supported image MIME types from magic bytes (`image/png`, `image/jpeg`, `image/gif`, `image/webp`).
pub fn sniff_image(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() >= 3 && bytes[0] == 0xff && bytes[1] == 0xd8 && bytes[2] == 0xff {
        return Some("image/jpeg");
    }
    if bytes.starts_with(&[0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]) {
        return Some("image/png");
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Some("image/gif");
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some("image/webp");
    }
    None
}

fn base_mime(mime: &str) -> String {
    mime.split(';')
        .next()
        .unwrap_or(mime)
        .trim()
        .to_ascii_lowercase()
}

fn preferred_image_type(types: &[&str]) -> Option<(String, &'static str)> {
    for &preferred in IMAGE_MIME_TYPES {
        if let Some(raw) = types
            .iter()
            .map(|t| t.trim())
            .find(|t| !t.is_empty() && base_mime(t) == preferred)
        {
            return Some((raw.to_owned(), preferred));
        }
    }
    None
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClipboardCommand {
    pub program: String,
    pub args: Vec<String>,
}

fn nonempty(env: &BTreeMap<String, String>, key: &str) -> bool {
    env.get(key).is_some_and(|v| !v.is_empty())
}

fn cmd(program: &str, args: &[&str]) -> ClipboardCommand {
    ClipboardCommand {
        program: program.to_owned(),
        args: args.iter().map(|s| (*s).to_owned()).collect(),
    }
}

fn native_clipboard_commands(
    env: &BTreeMap<String, String>,
    platform: &str,
) -> Vec<ClipboardCommand> {
    match platform {
        "macos" | "darwin" => vec![cmd("pbcopy", &[])],
        "windows" | "win32" => vec![cmd("clip", &[])],
        _ => {
            let mut commands = Vec::new();
            if nonempty(env, "TERMUX_VERSION") {
                commands.push(cmd("termux-clipboard-set", &[]));
            }
            if nonempty(env, "WAYLAND_DISPLAY") {
                // Explicit UTF-8 text/plain avoids wl-copy misclassifying text snippets (e.g., SVG/XML).
                commands.push(cmd("wl-copy", &["-t", "text/plain"]));
            }
            if nonempty(env, "DISPLAY") {
                commands.push(cmd("xclip", &["-selection", "clipboard"]));
                commands.push(cmd("xsel", &["--clipboard", "--input"]));
            }
            commands
        }
    }
}

/// Returns the ordered native clipboard commands to try on `platform` for the given `env`,
/// appending `clip.exe` on WSL when `WT_SESSION` is not set.
pub fn clipboard_copy_commands_with_wsl(
    env: &BTreeMap<String, String>,
    platform: &str,
    wsl: bool,
) -> Vec<ClipboardCommand> {
    let mut commands = native_clipboard_commands(env, platform);
    if wsl && !nonempty(env, "WT_SESSION") {
        commands.push(cmd("clip.exe", &[]));
    }
    commands
}

/// Returns the ordered native clipboard commands to try on `platform` for the given `env`.
pub fn clipboard_copy_commands(
    env: &BTreeMap<String, String>,
    platform: &str,
) -> Vec<ClipboardCommand> {
    clipboard_copy_commands_with_wsl(env, platform, is_wsl(platform, env))
}

/// Testable core for `copy_to_clipboard` with explicit `(env, platform, wsl)` and command runner.
pub fn copy_to_clipboard_with(
    text: &str,
    env: &BTreeMap<String, String>,
    platform: &str,
    wsl: bool,
    mut write_osc52: impl FnMut(&str),
    mut run_command: impl FnMut(&ClipboardCommand, &str) -> bool,
) {
    if text.is_empty() {
        return;
    }
    let mut emit_osc52 = || -> bool {
        if text.len() <= OSC52_MAX_BYTES {
            let seq = format!("\x1b]52;c;{}\x1b\\", STANDARD.encode(text.as_bytes()));
            write_osc52(&seq);
            true
        } else {
            false
        }
    };

    if wsl {
        let mut copied = false;
        for command in native_clipboard_commands(env, platform) {
            if run_command(&command, text) {
                copied = true;
                break;
            }
        }
        if !copied {
            let osc52_emitted = if nonempty(env, "WT_SESSION") {
                emit_osc52()
            } else {
                false
            };
            if !osc52_emitted {
                let _ = run_command(&cmd("clip.exe", &[]), text);
            }
        }
        return;
    }

    let _ = emit_osc52();
    for command in native_clipboard_commands(env, platform) {
        if run_command(&command, text) {
            break;
        }
    }
}

/// Copies `text` to the terminal via OSC 52 (when within the 75 KB limit) and attempts native
/// OS clipboard commands best-effort, using WSL `WT_SESSION` OSC 52 / `clip.exe` fallback on WSL.
pub fn copy_to_clipboard(text: &str, write_osc52: impl FnMut(&str)) {
    let env: BTreeMap<String, String> = std::env::vars().collect();
    let platform = host_platform();
    let wsl = is_wsl(platform, &env);
    copy_to_clipboard_with(text, &env, platform, wsl, write_osc52, try_spawn_clipboard);
}

fn try_spawn_clipboard(command: &ClipboardCommand, text: &str) -> bool {
    let Ok(mut child) = Command::new(&command.program)
        .args(&command.args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(text.as_bytes());
    }
    true
}

fn try_read_clipboard_command(command: &ClipboardCommand) -> Option<Vec<u8>> {
    let mut child = Command::new(&command.program)
        .args(&command.args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout.read_to_end(&mut buf);
        buf
    });
    let deadline = Instant::now() + CLIPBOARD_READ_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let bytes = reader.join().ok()?;
                return status.success().then_some(bytes);
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = reader.join();
                    return None;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = reader.join();
                return None;
            }
        }
    }
}

/// Testable core for `read_clipboard_image` with explicit `(env, platform)` and command runner.
///
/// Queries Wayland (`wl-paste`) and/or X11 (`xclip`) clipboard image targets on Linux.
/// Returns `Ok(None)` cleanly when no image is on the clipboard or tools are unavailable.
pub fn read_clipboard_image_with(
    env: &BTreeMap<String, String>,
    platform: &str,
    mut run_command: impl FnMut(&ClipboardCommand) -> Option<Vec<u8>>,
) -> Result<Option<ClipboardImage>, String> {
    if nonempty(env, "TERMUX_VERSION") {
        return Ok(None);
    }
    if platform == "linux" {
        let wayland = nonempty(env, "WAYLAND_DISPLAY")
            || env
                .get("XDG_SESSION_TYPE")
                .is_some_and(|v| v.eq_ignore_ascii_case("wayland"));
        let x11 = nonempty(env, "DISPLAY");

        let mut resolved: Option<Option<ClipboardImage>> = None;
        if wayland && let Some(types_raw) = run_command(&cmd("wl-paste", &["--list-types"])) {
            let types_text = String::from_utf8_lossy(&types_raw);
            let lines: Vec<&str> = types_text.lines().collect();
            if let Some((raw_type, canonical)) = preferred_image_type(&lines) {
                let bytes = run_command(&cmd("wl-paste", &["--type", &raw_type, "--no-newline"]))
                    .or_else(|| {
                        (canonical == "image/png")
                            .then(|| run_command(&cmd("wl-paste", &["-t", "image/png"])))
                            .flatten()
                    });
                match bytes {
                    Some(data) if !data.is_empty() => {
                        let mime_type = sniff_image(&data).unwrap_or(canonical).to_owned();
                        resolved = Some(Some(ClipboardImage {
                            bytes: data,
                            mime_type,
                        }));
                    }
                    Some(_) => resolved = Some(None),
                    None => {
                        return Err("Failed to read image bytes from Wayland clipboard".into());
                    }
                }
            } else {
                resolved = Some(None);
            }
        }

        if resolved.is_none() && x11 {
            if let Some(types_raw) = run_command(&cmd(
                "xclip",
                &["-selection", "clipboard", "-t", "TARGETS", "-o"],
            )) {
                let types_text = String::from_utf8_lossy(&types_raw);
                let lines: Vec<&str> = types_text.lines().collect();
                if let Some((raw_type, canonical)) = preferred_image_type(&lines) {
                    let bytes = run_command(&cmd(
                        "xclip",
                        &["-selection", "clipboard", "-t", &raw_type, "-o"],
                    ));
                    match bytes {
                        Some(data) if !data.is_empty() => {
                            let mime_type = sniff_image(&data).unwrap_or(canonical).to_owned();
                            resolved = Some(Some(ClipboardImage {
                                bytes: data,
                                mime_type,
                            }));
                        }
                        Some(_) => resolved = Some(None),
                        None => {
                            return Err("Failed to read image bytes from X11 clipboard".into());
                        }
                    }
                } else {
                    resolved = Some(None);
                }
            } else if let Some(data) = run_command(&cmd(
                "xclip",
                &["-selection", "clipboard", "-t", "image/png", "-o"],
            )) && let Some(mime) = sniff_image(&data)
            {
                resolved = Some(Some(ClipboardImage {
                    bytes: data,
                    mime_type: mime.to_owned(),
                }));
            }
        }

        if let Some(image) = resolved {
            return Ok(image.filter(|img| IMAGE_MIME_TYPES.contains(&img.mime_type.as_str())));
        }
    }
    Ok(None)
}

/// Reads an image from the OS clipboard (`wl-paste` on Wayland, `xclip` on X11).
pub fn read_clipboard_image() -> Result<Option<ClipboardImage>, String> {
    let env: BTreeMap<String, String> = std::env::vars().collect();
    let platform = host_platform();
    read_clipboard_image_with(&env, platform, try_read_clipboard_command)
}

/// Testable core for `read_clipboard_text` with explicit `(env, platform)` and command runner.
pub fn read_clipboard_text_with(
    env: &BTreeMap<String, String>,
    platform: &str,
    mut run_command: impl FnMut(&ClipboardCommand) -> Option<Vec<u8>>,
) -> Option<String> {
    let mut commands = Vec::new();
    if nonempty(env, "TERMUX_VERSION") {
        commands.push(cmd("termux-clipboard-get", &[]));
    }
    if platform == "linux" {
        if nonempty(env, "WAYLAND_DISPLAY") {
            commands.push(cmd("wl-paste", &["--no-newline", "--type", "text"]));
        }
        if nonempty(env, "DISPLAY") {
            commands.push(cmd("xclip", &["-selection", "clipboard", "-out"]));
            commands.push(cmd("xsel", &["--clipboard", "--output"]));
        }
    }
    for command in commands {
        if let Some(bytes) = run_command(&command) {
            let text = String::from_utf8_lossy(&bytes).into_owned();
            return (!text.is_empty()).then_some(text);
        }
    }
    None
}

/// Reads plain text from platform clipboard tools (`wl-paste`/`xclip`/`xsel`) with native fallback.
pub fn read_clipboard_text() -> Option<String> {
    let env: BTreeMap<String, String> = std::env::vars().collect();
    let platform = host_platform();
    if let Some(text) = read_clipboard_text_with(&env, platform, try_read_clipboard_command) {
        return Some(text);
    }
    if let Some(clipboard) = pi_rs_tui::native_platform::get_native_clipboard()
        && let Ok(pi_rs_tui::native_platform::ClipboardRead::Data(text)) = clipboard.get_text()
        && !text.is_empty()
    {
        return Some(text);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linux_wayland_passes_explicit_text_plain_mime_type_to_wl_copy() {
        let env = BTreeMap::from([("WAYLAND_DISPLAY".into(), "wayland-0".into())]);
        let commands = clipboard_copy_commands_with_wsl(&env, "linux", false);
        assert_eq!(
            commands,
            vec![ClipboardCommand {
                program: "wl-copy".into(),
                args: vec!["-t".into(), "text/plain".into()],
            }]
        );
    }

    #[test]
    fn copies_osc52_within_byte_limit_and_skips_empty() {
        let mut wrote = String::new();
        copy_to_clipboard_with(
            "",
            &BTreeMap::new(),
            "linux",
            false,
            |s| wrote.push_str(s),
            |_, _| false,
        );
        assert!(wrote.is_empty());

        copy_to_clipboard_with(
            "hello",
            &BTreeMap::new(),
            "linux",
            false,
            |s| wrote.push_str(s),
            |_, _| false,
        );
        assert_eq!(wrote, "\x1b]52;c;aGVsbG8=\x1b\\");
    }

    #[test]
    fn wsl_uses_wt_session_osc52_and_falls_back_to_clip_exe() {
        // Under Windows Terminal (WT_SESSION), WSL emits OSC 52 and skips clip.exe.
        let wt_env = BTreeMap::from([("WT_SESSION".into(), "guid-1".into())]);
        let mut osc = String::new();
        let mut ran = Vec::new();
        copy_to_clipboard_with(
            "hello",
            &wt_env,
            "linux",
            true,
            |s| osc.push_str(s),
            |c, _| {
                ran.push(c.program.clone());
                true
            },
        );
        assert_eq!(osc, "\x1b]52;c;aGVsbG8=\x1b\\");
        assert!(
            ran.is_empty(),
            "clip.exe should not run when WT_SESSION emitted OSC 52"
        );

        // Without WT_SESSION, WSL skips OSC 52 and falls back to clip.exe.
        let plain_env = BTreeMap::new();
        let mut osc2 = String::new();
        let mut ran2 = Vec::new();
        copy_to_clipboard_with(
            "hello",
            &plain_env,
            "linux",
            true,
            |s| osc2.push_str(s),
            |c, _| {
                ran2.push(c.program.clone());
                true
            },
        );
        assert!(osc2.is_empty());
        assert_eq!(ran2, vec!["clip.exe"]);
    }

    #[test]
    fn wayland_clipboard_image_reads_png_and_sniffs_mime() {
        let env = BTreeMap::from([("WAYLAND_DISPLAY".into(), "wayland-0".into())]);
        let png = vec![0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 9, 8, 7];
        let png_clone = png.clone();
        let res = read_clipboard_image_with(&env, "linux", move |c| {
            if c.program == "wl-paste" && c.args == ["--list-types"] {
                Some(b"text/plain\nimage/png\n".to_vec())
            } else if c.program == "wl-paste" && c.args == ["--type", "image/png", "--no-newline"] {
                Some(png_clone.clone())
            } else {
                None
            }
        });
        assert_eq!(
            res,
            Ok(Some(ClipboardImage {
                bytes: png,
                mime_type: "image/png".into(),
            }))
        );
    }

    #[test]
    fn x11_clipboard_image_reads_png_and_returns_none_for_text_only() {
        let env = BTreeMap::from([("DISPLAY".into(), ":0".into())]);
        let png = vec![0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 1, 2];
        let png_clone = png.clone();
        let img = read_clipboard_image_with(&env, "linux", move |c| {
            if c.program == "xclip" && c.args == ["-selection", "clipboard", "-t", "TARGETS", "-o"]
            {
                Some(b"UTF8_STRING\nimage/png\n".to_vec())
            } else if c.program == "xclip"
                && c.args == ["-selection", "clipboard", "-t", "image/png", "-o"]
            {
                Some(png_clone.clone())
            } else {
                None
            }
        });
        assert_eq!(
            img,
            Ok(Some(ClipboardImage {
                bytes: png,
                mime_type: "image/png".into(),
            }))
        );

        let text_only = read_clipboard_image_with(&env, "linux", |c| {
            if c.program == "xclip" && c.args == ["-selection", "clipboard", "-t", "TARGETS", "-o"]
            {
                Some(b"UTF8_STRING\nTEXT\n".to_vec())
            } else {
                None
            }
        });
        assert_eq!(text_only, Ok(None));
    }

    #[test]
    fn clipboard_image_reports_error_when_advertised_image_read_fails() {
        let env = BTreeMap::from([("WAYLAND_DISPLAY".into(), "wayland-0".into())]);
        let err = read_clipboard_image_with(&env, "linux", |c| {
            if c.program == "wl-paste" && c.args == ["--list-types"] {
                Some(b"image/png\n".to_vec())
            } else {
                None
            }
        });
        assert!(err.is_err());
    }
}

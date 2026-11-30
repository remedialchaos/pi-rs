//! Launcher-side OS actions: `$EDITOR` editing and browser open
//! (ported from `apps/p2/src/hosts/tui-actions.ts`).

use super::clipboard::sniff_image;
use reqwest::{Client, Url, header};
use serde_json::{Value, json};
use std::env;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

const MAX_EDITOR_BYTES: usize = 1024 * 1024;
pub const MAX_UPLOAD_BYTES: u64 = 25 * 1024 * 1024;
pub const MAX_ATTACHMENTS: usize = 20;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalAttachment {
    pub path: PathBuf,
    pub name: String,
    pub size: u64,
    pub mime_type: String,
    pub is_image: bool,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UploadedAttachment {
    pub id: String,
    pub name: String,
    pub size: u64,
    pub mime_type: Option<String>,
}

pub fn format_attachment_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{} KB", (bytes as f64 / 1024.0).round() as u64)
    } else {
        format!("{:.1} MB", bytes as f64 / 1_048_576.0)
    }
}

pub fn sanitize_upload_name(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or(raw);
    let cleaned: String = base
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim_start_matches(['.', ' ', '\t']).trim();
    let mut name = if trimmed.is_empty() {
        "attachment".to_owned()
    } else {
        trimmed.to_owned()
    };
    while name.len() > 255 {
        name.pop();
    }
    name
}

/// Resolves a local file path as typed or dropped in `/attach`: handles surrounding quotes,
/// `file://` URLs, backslash escapes, `~`/`~/`, and relative paths against `base_dir`.
pub fn resolve_local_path(raw: &str, base_dir: Option<&Path>) -> Option<PathBuf> {
    let mut path = raw.trim().to_owned();
    if path.is_empty() || path.len() > 4096 || path.contains('\0') {
        return None;
    }
    if (path.starts_with('"') && path.ends_with('"') && path.len() >= 2)
        || (path.starts_with('\'') && path.ends_with('\'') && path.len() >= 2)
    {
        path = path[1..path.len() - 1].to_owned();
    }
    if path.starts_with("file://") {
        let parsed = Url::parse(&path).ok()?;
        return parsed.to_file_path().ok();
    }
    if path.contains('\\') {
        let mut unescaped = String::with_capacity(path.len());
        let mut chars = path.chars();
        while let Some(ch) = chars.next() {
            if ch == '\\'
                && let Some(next) = chars.next()
            {
                unescaped.push(next);
            } else {
                unescaped.push(ch);
            }
        }
        path = unescaped;
    }
    if path == "~" || path.starts_with("~/") {
        let home = env::home_dir()?;
        let rest = path.strip_prefix("~/").unwrap_or("");
        return Some(if rest.is_empty() {
            home
        } else {
            home.join(rest)
        });
    }
    let candidate = PathBuf::from(&path);
    if candidate.is_absolute() {
        Some(candidate)
    } else if let Some(base) = base_dir.filter(|p| !p.as_os_str().is_empty()) {
        Some(base.join(candidate))
    } else {
        env::current_dir().ok().map(|cwd| cwd.join(candidate))
    }
}

fn image_mime_from_ext(name: &str) -> Option<&'static str> {
    match name.rsplit('.').next()?.to_ascii_lowercase().as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        _ => None,
    }
}

fn classify_mime(name: &str, bytes: &[u8]) -> (String, bool) {
    if let Some(mime) = sniff_image(bytes).or_else(|| image_mime_from_ext(name)) {
        return (mime.to_owned(), true);
    }
    let ext = name
        .rsplit('.')
        .next()
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    let mime = match ext.as_str() {
        "txt" | "md" | "rs" | "ts" | "tsx" | "js" | "jsx" | "py" | "toml" | "yaml" | "yml"
        | "sh" | "css" | "html" | "xml" | "csv" | "log" => "text/plain",
        "json" => "application/json",
        "pdf" => "application/pdf",
        _ => {
            let sample = &bytes[..bytes.len().min(8192)];
            if !sample.contains(&0) && std::str::from_utf8(sample).is_ok() {
                "text/plain"
            } else {
                "application/octet-stream"
            }
        }
    };
    (mime.to_owned(), false)
}

/// Opens and validates a local file for `/attach` (regular file, <= 25 MiB, MIME & image/text/binary classification).
pub fn read_local_attachment(
    raw_path: &str,
    base_dir: Option<&Path>,
) -> Result<LocalAttachment, String> {
    let path = resolve_local_path(raw_path, base_dir)
        .ok_or_else(|| format!("Invalid attachment path: {}", raw_path.trim()))?;
    let sym_meta = fs::symlink_metadata(&path)
        .map_err(|err| format!("Cannot stat {}: {err}", path.display()))?;
    if sym_meta.file_type().is_symlink() {
        return Err(format!(
            "Refusing to attach symlink directly: {}",
            path.display()
        ));
    }
    if !sym_meta.is_file() {
        return Err(format!("Not a regular file: {}", path.display()));
    }
    if sym_meta.len() > MAX_UPLOAD_BYTES {
        return Err(format!(
            "File exceeds 25 MiB limit ({})",
            format_attachment_size(sym_meta.len())
        ));
    }
    let mut file =
        fs::File::open(&path).map_err(|err| format!("Cannot open {}: {err}", path.display()))?;
    let meta = file
        .metadata()
        .map_err(|err| format!("Cannot stat {}: {err}", path.display()))?;
    if !meta.is_file() {
        return Err(format!("Not a regular file: {}", path.display()));
    }
    if meta.len() > MAX_UPLOAD_BYTES {
        return Err(format!(
            "File exceeds 25 MiB limit ({})",
            format_attachment_size(meta.len())
        ));
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    std::io::Read::read_to_end(&mut file, &mut bytes)
        .map_err(|err| format!("Failed to read {}: {err}", path.display()))?;
    if bytes.len() as u64 > MAX_UPLOAD_BYTES {
        return Err(format!(
            "File exceeds 25 MiB limit ({})",
            format_attachment_size(bytes.len() as u64)
        ));
    }
    let name = sanitize_upload_name(
        path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("attachment"),
    );
    let (mime_type, is_image) = classify_mime(&name, &bytes);
    Ok(LocalAttachment {
        path,
        name,
        size: bytes.len() as u64,
        mime_type,
        is_image,
        bytes,
    })
}

/// Uploads raw bytes to the `p2` server's `POST /upload?session=...&name=...` route.
pub async fn upload_attachment_http(
    client: &Client,
    base_url: &Url,
    origin: &str,
    cookie: &str,
    session: &str,
    name: &str,
    bytes: Vec<u8>,
) -> Result<UploadedAttachment, String> {
    if bytes.len() as u64 > MAX_UPLOAD_BYTES {
        return Err("File exceeds 25 MiB limit".into());
    }
    let safe_name = sanitize_upload_name(name);
    let mut upload_url = base_url
        .join("/upload")
        .map_err(|e| format!("Invalid upload URL: {e}"))?;
    upload_url
        .query_pairs_mut()
        .append_pair("session", session)
        .append_pair("name", &safe_name);
    let mut req = client
        .post(upload_url)
        .timeout(Duration::from_secs(60))
        .header(header::ORIGIN, origin)
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .body(bytes.clone());
    if !cookie.is_empty() {
        req = req.header(header::COOKIE, cookie);
    }
    let response = req
        .send()
        .await
        .map_err(|e| format!("Upload request failed: {e}"))?;
    let status = response.status();
    let text = response.text().await.unwrap_or_default();
    let parsed: Option<Value> = serde_json::from_str(&text).ok();
    if !status.is_success() {
        let detail = parsed
            .as_ref()
            .and_then(|v| v["error"].as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("HTTP {}", status.as_u16()));
        return Err(format!("Upload rejected: {detail}"));
    }
    let value = parsed.ok_or_else(|| "Invalid upload response".to_owned())?;
    let id = value["id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Missing upload ID in server response".to_owned())?
        .to_owned();
    let returned_name = value["name"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(|s| s.chars().take(255).collect())
        .unwrap_or(safe_name);
    let returned_size = value["size"].as_u64().unwrap_or(bytes.len() as u64);
    let mime_type = value["mimeType"]
        .as_str()
        .map(|s| s.chars().take(100).collect());
    Ok(UploadedAttachment {
        id,
        name: returned_name,
        size: returned_size,
        mime_type,
    })
}

/// Triggers the server dev-restart action (local Unix `dev.sock` when available, otherwise `POST /__p2_dev`).
pub async fn request_dev_restart(
    local: bool,
    data_dir: Option<&Path>,
    client: &Client,
    base_url: &Url,
    origin: &str,
    cookie: &str,
) -> Result<String, String> {
    #[cfg(not(unix))]
    let _ = (local, data_dir);

    #[cfg(unix)]
    if local
        && let Some(dir) = data_dir
        && dir.join("dev.sock").exists()
    {
        return match crate::hosts::dev::channel::send(dir, &crate::hosts::dev::DevCommand::Restart)
            .await
        {
            Ok(res) if res.ok => Ok(if res.message.is_empty() {
                "Restart requested".into()
            } else {
                res.message
            }),
            Ok(res) => Err(if res.message.is_empty() {
                "Dev server refused restart".into()
            } else {
                res.message
            }),
            Err(err) => {
                // Connection reset while the server exits on restart counts as requested.
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::ConnectionReset
                        | std::io::ErrorKind::BrokenPipe
                        | std::io::ErrorKind::UnexpectedEof
                ) {
                    Ok("Restart requested; reconnecting…".into())
                } else {
                    Err(format!("Dev restart failed: {err}"))
                }
            }
        };
    }

    let endpoint = base_url
        .join("/__p2_dev")
        .map_err(|e| format!("Invalid dev endpoint URL: {e}"))?;
    let mut req = client
        .post(endpoint)
        .timeout(Duration::from_secs(120))
        .header(header::ORIGIN, origin)
        .header(header::CONTENT_TYPE, "application/json")
        .body(json!({ "action": "restart" }).to_string());
    if !cookie.is_empty() {
        req = req.header(header::COOKIE, cookie);
    }
    match req.send().await {
        Ok(resp) => {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            let message = serde_json::from_str::<Value>(&text)
                .ok()
                .and_then(|v| v["message"].as_str().map(str::to_owned))
                .unwrap_or_default();
            if status.is_success() {
                Ok(if message.is_empty() {
                    "Restart requested".into()
                } else {
                    message
                })
            } else if status.as_u16() == 403 || status.as_u16() == 404 {
                Err(if message.is_empty() {
                    "Server dev restart unavailable (run server in dev mode)".into()
                } else {
                    message
                })
            } else {
                Err(if message.is_empty() {
                    format!("Server refused restart (HTTP {})", status.as_u16())
                } else {
                    message
                })
            }
        }
        Err(err) if err.is_body() || err.is_request() || err.is_decode() => {
            Ok("Restart requested; reconnecting…".into())
        }
        Err(err) => Err(format!("Dev restart request failed: {err}")),
    }
}

pub fn resolve_editor_argv(configured: Option<&str>) -> Vec<String> {
    let env_editor = env::var("VISUAL")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| env::var("EDITOR").ok().filter(|s| !s.trim().is_empty()));
    let chosen = configured
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned)
        .or(env_editor)
        .unwrap_or_else(|| {
            if cfg!(windows) {
                "notepad".to_string()
            } else {
                "vi".to_string()
            }
        });
    split_args(&chosen)
}

fn split_args(cmd: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    for ch in cmd.chars() {
        match quote {
            Some(q) if ch == q => quote = None,
            Some(_) => current.push(ch),
            None if ch == '\'' || ch == '"' => quote = Some(ch),
            None if ch.is_whitespace() => {
                if !current.is_empty() {
                    parts.push(std::mem::take(&mut current));
                }
            }
            None => current.push(ch),
        }
    }
    if !current.is_empty() {
        parts.push(current);
    }
    parts
}

/// Writes `initial` to a `0600` temp `.md` file, invokes the external editor synchronously,
/// and returns the edited contents (bounded to 1 MiB).
pub fn run_external_editor(initial: &str, argv: &[String]) -> Result<Option<String>, String> {
    let (program, args) = argv
        .split_first()
        .ok_or_else(|| "No external editor configured".to_string())?;
    if initial.len() > MAX_EDITOR_BYTES {
        return Err("Editor content exceeds 1 MiB limit".to_string());
    }
    let dir = env::temp_dir().join(format!("p2-tui-editor-{}", uuid::Uuid::new_v4()));
    let mut dir_builder = fs::DirBuilder::new();
    dir_builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        dir_builder.mode(0o700);
    }
    dir_builder
        .create(&dir)
        .map_err(|e| format!("Failed to prepare temp dir for editor: {e}"))?;

    let file_path = dir.join("prompt.md");
    let result = (|| -> Result<Option<String>, String> {
        let mut opts = fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts
            .open(&file_path)
            .map_err(|e| format!("Failed to create editor buffer: {e}"))?;
        file.write_all(initial.as_bytes())
            .map_err(|e| format!("Failed to write editor buffer: {e}"))?;
        drop(file);

        let status = Command::new(program)
            .args(args)
            .arg(&file_path)
            .stdin(Stdio::inherit())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .status()
            .map_err(|e| format!("Failed to launch {program}: {e}"))?;
        if !status.success() {
            return Err(format!("Editor exited with status {status}"));
        }

        let bytes =
            fs::read(&file_path).map_err(|e| format!("Failed to read edited buffer: {e}"))?;
        if bytes.len() > MAX_EDITOR_BYTES {
            return Err("Edited content exceeds 1 MiB limit".to_string());
        }
        let edited =
            String::from_utf8(bytes).map_err(|_| "Edited file is not valid UTF-8".to_string())?;
        Ok((edited != initial).then_some(edited))
    })();

    let _ = fs::remove_file(&file_path);
    let _ = fs::remove_dir(&dir);
    result
}

/// Validates URL scheme & origin policy and opens the visitor's browser.
pub fn open_browser(url: &Url, allowed_origin: Option<&str>) -> Result<(), String> {
    if !matches!(url.scheme(), "http" | "https") {
        return Err(format!("Unsupported URL scheme: {}", url.scheme()));
    }
    if let Some(origin) = allowed_origin
        && url.origin().ascii_serialization() != origin
    {
        return Err(format!("URL leaves allowed origin {origin}"));
    }
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = Command::new("open");
        c.arg(url.as_str());
        c
    };
    #[cfg(target_os = "windows")]
    let mut cmd = {
        let mut c = Command::new("cmd");
        c.args(["/C", "start", "", url.as_str()]);
        c
    };
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let mut cmd = {
        let mut c = Command::new("xdg-open");
        c.arg(url.as_str());
        c
    };
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Failed to open browser: {e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_editor_argv_splits_quoted_args_and_flags() {
        let argv = resolve_editor_argv(Some("code --wait \"--new-window\""));
        assert_eq!(argv, vec!["code", "--wait", "--new-window"]);
        assert!(!resolve_editor_argv(None).is_empty());
    }

    #[test]
    fn open_browser_rejects_non_http_and_mismatched_origins()
    -> Result<(), Box<dyn std::error::Error>> {
        let file_url = Url::parse("file:///etc/passwd")?;
        assert!(open_browser(&file_url, None).is_err());
        let foreign = Url::parse("https://evil.example/steal")?;
        assert!(open_browser(&foreign, Some("http://127.0.0.1:8788")).is_err());
        Ok(())
    }

    #[test]
    fn read_local_attachment_validates_files_and_classifies_image_text_binary()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let png_path = dir.path().join("shot.png");
        let png_bytes = vec![0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 1];
        fs::write(&png_path, &png_bytes)?;
        let img = read_local_attachment("shot.png", Some(dir.path()))?;
        assert!(img.is_image);
        assert_eq!(img.mime_type, "image/png");
        assert_eq!(img.name, "shot.png");
        assert_eq!(img.bytes, png_bytes);

        let txt_path = dir.path().join("notes.txt");
        fs::write(&txt_path, b"hello attachment")?;
        let quoted = format!("\"{}\"", txt_path.display());
        let txt = read_local_attachment(&quoted, None)?;
        assert!(!txt.is_image);
        assert_eq!(txt.mime_type, "text/plain");
        assert_eq!(txt.size, 16);

        let bin_path = dir.path().join("blob.bin");
        fs::write(&bin_path, [0u8, 0xff, 0xfe, 1])?;
        let bin = read_local_attachment("blob.bin", Some(dir.path()))?;
        assert!(!bin.is_image);
        assert_eq!(bin.mime_type, "application/octet-stream");

        assert!(read_local_attachment("missing.txt", Some(dir.path())).is_err());
        assert!(read_local_attachment(&dir.path().to_string_lossy(), None).is_err());

        #[cfg(unix)]
        {
            let link_path = dir.path().join("link.txt");
            std::os::unix::fs::symlink(&txt_path, &link_path)?;
            assert!(read_local_attachment("link.txt", Some(dir.path())).is_err());
        }
        Ok(())
    }
}

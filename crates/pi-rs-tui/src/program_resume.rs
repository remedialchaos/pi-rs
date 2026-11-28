//! OSC 7577 program resume framing.

use std::path::Path;

use base64::{Engine, engine::general_purpose::STANDARD};

/// Formats a resume command that meets the terminal protocol's size and input limits.
///
/// `mac` returns the lowercase hex SHA-256 digest of the report body followed by a
/// colon and the terminal token. The caller retains the token.
pub fn format_program_resume(
    argv: &[String],
    cwd: Option<&Path>,
    pid: u32,
    time: u64,
    mac: impl FnOnce(&str) -> String,
) -> Option<String> {
    let program = argv.first()?;
    let bare = !program.is_empty() && !program.starts_with('-') && !program.contains(['/', '\\']);
    if argv.len() > 64
        || (!bare && !Path::new(program).is_absolute())
        || argv.iter().any(|arg| arg.chars().any(char::is_control))
    {
        return None;
    }
    let argv = argv
        .iter()
        .map(|arg| STANDARD.encode(arg))
        .collect::<Vec<_>>()
        .join(",");
    let mut fields = format!("argv={argv}");
    if let Some(cwd) = cwd {
        let text = cwd.to_str()?;
        if !cwd.is_absolute() || text.chars().any(char::is_control) {
            return None;
        }
        fields.push_str(&format!(":cwd={}", STANDARD.encode(text)));
    }
    let report = format_report(&fields, pid, time, mac);
    (report.len() <= 2048).then_some(report)
}

/// Formats a report that clears the program's saved resume command.
pub fn format_program_resume_clear(
    pid: u32,
    time: u64,
    mac: impl FnOnce(&str) -> String,
) -> String {
    format_report("clear=1", pid, time, mac)
}

fn format_report(fields: &str, pid: u32, time: u64, mac: impl FnOnce(&str) -> String) -> String {
    let body = format!("pid={pid}:time={time}:{fields}");
    let digest = mac(&body);
    format!("\x1b]7577;{body}:mac={digest}\x1b\\")
}

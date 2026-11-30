//! Resolution for configuration values in `models.json` that may be shell commands (`!cmd`),
//! environment variable templates (`$VAR`, `${VAR}`, `$$`, `$!`), or literals.
//!
//! Port of `apps/p2/plugins/models/config-value.ts`.

use std::{
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use indexmap::IndexMap;

use crate::runtime::logs::process_logs;

const COMMAND_TIMEOUT: Duration = Duration::from_secs(10);

enum TemplatePart {
    Literal(String),
    Env(String),
}

enum ConfigValueRef<'a> {
    Command(&'a str),
    Template(Vec<TemplatePart>),
}

fn is_env_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

fn is_env_cont(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn is_valid_env_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    !bytes.is_empty() && is_env_start(bytes[0]) && bytes[1..].iter().all(|&b| is_env_cont(b))
}

fn append_literal(parts: &mut Vec<TemplatePart>, value: &str) {
    if value.is_empty() {
        return;
    }
    if let Some(TemplatePart::Literal(prev)) = parts.last_mut() {
        prev.push_str(value);
        return;
    }
    parts.push(TemplatePart::Literal(value.to_owned()));
}

fn parse_template(config: &str) -> Vec<TemplatePart> {
    let mut parts = Vec::new();
    let bytes = config.as_bytes();
    let mut index = 0usize;

    while index < bytes.len() {
        let Some(rel_dollar) = config[index..].find('$') else {
            append_literal(&mut parts, &config[index..]);
            break;
        };
        let dollar = index + rel_dollar;
        append_literal(&mut parts, &config[index..dollar]);

        let Some(&next) = bytes.get(dollar + 1) else {
            append_literal(&mut parts, "$");
            break;
        };

        if next == b'$' || next == b'!' {
            append_literal(&mut parts, &config[dollar + 1..dollar + 2]);
            index = dollar + 2;
            continue;
        }

        if next == b'{' {
            if let Some(rel_end) = config[dollar + 2..].find('}') {
                let end = dollar + 2 + rel_end;
                let name = &config[dollar + 2..end];
                if is_valid_env_name(name) {
                    parts.push(TemplatePart::Env(name.to_owned()));
                } else {
                    append_literal(&mut parts, &config[dollar..=end]);
                }
                index = end + 1;
                continue;
            }
            append_literal(&mut parts, "$");
            index = dollar + 1;
            continue;
        }

        if is_env_start(next) {
            let mut end = dollar + 2;
            while end < bytes.len() && is_env_cont(bytes[end]) {
                end += 1;
            }
            parts.push(TemplatePart::Env(config[dollar + 1..end].to_owned()));
            index = end;
            continue;
        }

        append_literal(&mut parts, "$");
        index = dollar + 1;
    }

    parts
}

fn parse_reference(config: &str) -> ConfigValueRef<'_> {
    if let Some(cmd) = config.strip_prefix('!') {
        ConfigValueRef::Command(cmd)
    } else {
        ConfigValueRef::Template(parse_template(config))
    }
}

fn resolve_env(name: &str, env: Option<&IndexMap<String, String>>) -> Option<String> {
    if let Some(val) = env.and_then(|map| map.get(name)).filter(|v| !v.is_empty()) {
        return Some(val.clone());
    }
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

/// Returns whether `config` is a shell command value (`!command`).
pub fn is_command_config_value(config: &str) -> bool {
    matches!(parse_reference(config), ConfigValueRef::Command(_))
}

/// Returns the deduplicated environment variable names referenced by `config` (empty for `!cmd`).
pub fn get_config_value_env_var_names(config: &str) -> Vec<String> {
    let ConfigValueRef::Template(parts) = parse_reference(config) else {
        return Vec::new();
    };
    let mut names = Vec::new();
    for part in parts {
        if let TemplatePart::Env(name) = part
            && !names.contains(&name)
        {
            names.push(name);
        }
    }
    names
}

fn execute_command(command: &str) -> Option<String> {
    let mut cmd = if cfg!(windows) {
        let mut c = Command::new("cmd");
        c.args(["/C", command]);
        c
    } else {
        let shell = std::env::var("SHELL")
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "/bin/sh".to_owned());
        let mut c = Command::new(shell);
        c.args(["-c", command]);
        c
    };

    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;

    let deadline = Instant::now() + COMMAND_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    return None;
                }
                let output = child.wait_with_output().ok()?;
                let text = String::from_utf8(output.stdout).ok()?;
                let trimmed = text.trim();
                return (!trimmed.is_empty()).then(|| trimmed.to_owned());
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(_) => return None,
        }
    }
}

/// Resolves a config value (`!cmd`, `$VAR`/`${VAR}` template, or literal) and registers the
/// resolved value with the process log redactor.
pub fn resolve_config_value_uncached(
    config: &str,
    env: Option<&IndexMap<String, String>>,
) -> Option<String> {
    let resolved = match parse_reference(config) {
        ConfigValueRef::Command(cmd) => execute_command(cmd),
        ConfigValueRef::Template(parts) => {
            let mut out = String::new();
            for part in parts {
                match part {
                    TemplatePart::Literal(lit) => out.push_str(&lit),
                    TemplatePart::Env(name) => {
                        let val = resolve_env(&name, env)?;
                        out.push_str(&val);
                    }
                }
            }
            Some(out)
        }
    };
    if let Some(ref secret) = resolved {
        process_logs().add_secret(secret);
    }
    resolved
}

/// Resolves a config value or returns a descriptive error message.
pub fn resolve_config_value_or_err(
    config: &str,
    description: &str,
    env: Option<&IndexMap<String, String>>,
) -> Result<String, String> {
    if let Some(val) = resolve_config_value_uncached(config, env) {
        return Ok(val);
    }
    match parse_reference(config) {
        ConfigValueRef::Command(_) => Err(format!(
            "Failed to resolve {description} from shell command"
        )),
        ConfigValueRef::Template(_) => {
            let missing: Vec<String> = get_config_value_env_var_names(config)
                .into_iter()
                .filter(|name| resolve_env(name, env).is_none())
                .collect();
            match missing.len() {
                1 => Err(format!(
                    "Failed to resolve {description} from environment variable: {}",
                    missing[0]
                )),
                n if n > 1 => Err(format!(
                    "Failed to resolve {description} from environment variables: {}",
                    missing.join(", ")
                )),
                _ => Err(format!("Failed to resolve {description}")),
            }
        }
    }
}

/// Resolves all values in a header map using the same rules as API keys.
pub fn resolve_headers_or_err(
    headers: Option<&IndexMap<String, String>>,
    description: &str,
    env: Option<&IndexMap<String, String>>,
) -> Result<Option<IndexMap<String, String>>, String> {
    let Some(headers) = headers else {
        return Ok(None);
    };
    if headers.is_empty() {
        return Ok(None);
    }
    let mut resolved = IndexMap::with_capacity(headers.len());
    for (key, value) in headers {
        let val =
            resolve_config_value_or_err(value, &format!("{description} header \"{key}\""), env)?;
        resolved.insert(key.clone(), val);
    }
    Ok(Some(resolved))
}

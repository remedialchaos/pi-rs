use std::{
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

use pi_rs_tui::{Terminal, format_program_resume, format_program_resume_clear};
use sha2::{Digest, Sha256};

use super::{Bound, InteractiveOptions};
use crate::{config, core::session_manager::get_default_session_dir};

#[derive(PartialEq)]
struct Command {
    argv: Vec<String>,
    cwd: PathBuf,
}

pub(super) struct Reporter {
    token: String,
    reported: Option<Command>,
}

impl Reporter {
    pub(super) fn new(token: String) -> Self {
        Self {
            token,
            reported: None,
        }
    }

    pub(super) fn report(
        &mut self,
        bound: &Bound,
        options: &InteractiveOptions,
        terminal: &mut dyn Terminal,
        repeat: bool,
    ) {
        let command = command(bound, options);
        if command != self.reported || repeat && command.is_some() {
            let sender = Sender::now(&self.token);
            let envelope = command.as_ref().and_then(|command| sender.report(command));
            terminal.write(&envelope.unwrap_or_else(|| sender.clear()));
            self.reported = command;
        }
    }

    pub(super) fn clear(&mut self, terminal: &mut dyn Terminal) {
        if self.reported.take().is_some() {
            terminal.write(&Sender::now(&self.token).clear());
        }
    }
}

fn command(bound: &Bound, options: &InteractiveOptions) -> Option<Command> {
    let manager = bound.session.session_manager();
    let session = manager.disk()?.lock();
    if !session.is_persisted() || !session.get_session_file()?.is_file() {
        return None;
    }
    let cwd = PathBuf::from(session.get_cwd());
    if !options.program_resume_flags.is_empty() && cwd != std::env::current_dir().ok()? {
        return None;
    }
    let mut argv = vec!["pi".into()];
    if config::home_dir().map_or(true, |home| options.agent_dir != home.join(".pi/agent")) {
        let dir = std::path::absolute(&options.agent_dir).ok()?;
        argv.extend(["--agent-dir".into(), dir.to_str()?.into()]);
    }
    if session.get_session_dir() != get_default_session_dir(&cwd) {
        argv.extend([
            "--session-dir".into(),
            session.get_session_dir().to_str()?.into(),
        ]);
    }
    argv.extend(["--session".into(), session.get_session_id().into()]);
    argv.extend(options.program_resume_flags.iter().cloned());
    Some(Command { argv, cwd })
}

struct Sender<'a> {
    token: &'a str,
    pid: u32,
    time: u64,
}

impl<'a> Sender<'a> {
    fn now(token: &'a str) -> Self {
        Self {
            token,
            pid: std::process::id(),
            time: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
        }
    }

    fn report(&self, command: &Command) -> Option<String> {
        format_program_resume(
            &command.argv,
            Some(&command.cwd),
            self.pid,
            self.time,
            |body| self.mac(body),
        )
    }

    fn clear(&self) -> String {
        format_program_resume_clear(self.pid, self.time, |body| self.mac(body))
    }

    fn mac(&self, body: &str) -> String {
        let token = self.token;
        format!("{:x}", Sha256::digest(format!("{body}:{token}")))
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn authenticated_resume_report_matches_terminal_protocol() {
        let sender = Sender {
            token: "dummy-token-replace-me",
            pid: 74877,
            time: 1795543200,
        };
        let mut command = Command {
            argv: vec!["lazygit".into()],
            cwd: PathBuf::from("/home/user/src/project"),
        };
        assert_eq!(
            sender.report(&command).as_deref(),
            Some(concat!(
                "\x1b]7577;pid=74877:time=1795543200:argv=bGF6eWdpdA==:",
                "cwd=L2hvbWUvdXNlci9zcmMvcHJvamVjdA==:",
                "mac=35cb909805c380336efd3689a125acc774a9dec8422a1d21492ebec06ca758e1\x1b\\"
            ))
        );
        command.argv.push("control\u{009f}".into());
        assert!(sender.report(&command).is_none());
    }
}

//! The data directory's sockets: `server.sock` and `supervisor.sock` are each a lock and the
//! command's channel (one JSON line each way). POSIX only: p3 refuses to run on Windows.

use std::{future::Future, path::Path, pin::Pin, sync::Arc, time::Duration};

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[cfg(unix)]
use {
    pi_rs_chord::{context::Context, node::workers::ProcessLock},
    std::os::unix::fs::MetadataExt,
    tokio::{
        io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
        net::{UnixListener, UnixStream},
    },
};

/// A held socket: `release` closes it and removes its file.
pub struct HeldSocket {
    #[cfg(unix)]
    path: std::path::PathBuf,
    #[cfg(unix)]
    ino: u64,
    #[cfg(unix)]
    shutdown: Option<tokio::sync::oneshot::Sender<()>>,
    #[cfg(unix)]
    task: Option<tokio::task::JoinHandle<()>>,
}

impl HeldSocket {
    /// Closes the listener and removes the socket file if it is still ours (same inode).
    pub async fn release(mut self) {
        #[cfg(unix)]
        {
            if let Some(tx) = self.shutdown.take() {
                let _ = tx.send(());
            }
            if let Some(task) = self.task.take() {
                let _ = task.await;
            }
            if let Ok(meta) = std::fs::symlink_metadata(&self.path)
                && meta.ino() == self.ino
            {
                let _ = std::fs::remove_file(&self.path);
            }
        }
    }
}

#[cfg(unix)]
impl Drop for HeldSocket {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
        if let Ok(meta) = std::fs::symlink_metadata(&self.path)
            && meta.ino() == self.ino
        {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// What a held socket answers a request with: one JSON value each way.
pub type Answer = Arc<
    dyn Fn(Value) -> Pin<Box<dyn Future<Output = Value> + Send + 'static>> + Send + Sync + 'static,
>;

/// The outcome of taking a socket: taken, or held by a live process.
pub enum Taken {
    Taken(HeldSocket),
    Held,
}

/// What the command asks the server: what it is, or to run one of the plugins' commands.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum ServerRequest {
    Status,
    Command { name: String },
}

/// What the server answers its `status`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum ServerStatus {
    Starting {
        pid: u32,
        workers: Vec<u32>,
    },
    Running {
        pid: u32,
        workers: Vec<u32>,
        port: u16,
        version: String,
        #[serde(rename = "startedAt")]
        started_at: u64,
    },
}

/// What the server answers a `command`, or a request it does not know.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum ServerAnswer {
    Starting {
        pid: u32,
        workers: Vec<u32>,
    },
    Running {
        pid: u32,
        workers: Vec<u32>,
        port: u16,
        version: String,
        #[serde(rename = "startedAt")]
        started_at: u64,
    },
    Answer {
        value: Value,
    },
    Unknown {
        name: String,
    },
    Failed {
        error: String,
    },
    Invalid,
}

/// What the command asks the supervisor.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum SupervisorRequest {
    Status,
    Stop,
}

/// What the supervisor answers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum SupervisorAnswer {
    Supervising { pid: u32, server: Option<u32> },
    Stopping,
    Invalid,
}

/// What asking a holder gave: no holder, a holder that did not answer in time, or its answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reply<A> {
    None,
    Silent,
    Answered(A),
}

/// Socket path errors.
#[derive(Debug, thiserror::Error)]
pub enum SocketError {
    #[error("p3: socket path too long ({len} bytes, max {max}): {path}")]
    PathTooLong {
        path: String,
        len: usize,
        max: usize,
    },
    #[error("p3: local sockets are not supported on this platform")]
    Unsupported,
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// Checks that `server.sock` and `supervisor.sock` (plus temporary take names) fit in POSIX `SUN_LEN`.
pub fn check_socket_paths(data_dir: &Path) -> Result<(), SocketError> {
    #[cfg(unix)]
    {
        // Linux sockaddr_un.sun_path is 108 bytes; macOS is 104. Use 103 as safe portable limit,
        // and account for temporary dot-file suffix `.take-<16 hex>.sock` (23 bytes).
        const MAX_SUN_PATH: usize = 103;
        for name in ["server.sock", "supervisor.sock"] {
            let full = data_dir.join(name);
            let len = full.as_os_str().len();
            if len > MAX_SUN_PATH {
                return Err(SocketError::PathTooLong {
                    path: full.display().to_string(),
                    len,
                    max: MAX_SUN_PATH,
                });
            }
        }
        let temp_sample = data_dir.join(".take-0123456789abcdef.sock");
        let len = temp_sample.as_os_str().len();
        if len > MAX_SUN_PATH {
            return Err(SocketError::PathTooLong {
                path: temp_sample.display().to_string(),
                len,
                max: MAX_SUN_PATH,
            });
        }
        Ok(())
    }
    #[cfg(not(unix))]
    {
        let _ = data_dir;
        Err(SocketError::Unsupported)
    }
}

/// Takes the socket at `path` and answers each request with `answer`; `Taken::Held` when a live
/// process holds it.
#[cfg(unix)]
pub async fn take_socket(
    path: &Path,
    _context: &Context,
    answer: Answer,
) -> Result<Taken, SocketError> {
    let parent = path
        .parent()
        .ok_or_else(|| std::io::Error::other("socket path has no parent"))?;
    let guard_path = parent.join(format!(
        ".{}.guard",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("sock")
    ));
    let _guard = ProcessLock::acquire(&guard_path, Duration::from_secs(5))
        .await
        .map_err(|e| std::io::Error::other(e.to_string()))?;

    // Probe existing socket: if a live process answers, it is held.
    if path.exists() {
        if UnixStream::connect(path).await.is_ok() {
            return Ok(Taken::Held);
        }
        let _ = std::fs::remove_file(path);
    }

    let temp_name = format!(
        ".take-{}.sock",
        &uuid::Uuid::new_v4().simple().to_string()[..16]
    );
    let temp_path = parent.join(temp_name);
    let listener = UnixListener::bind(&temp_path)?;
    std::fs::rename(&temp_path, path)?;
    let ino = std::fs::symlink_metadata(path)?.ino();

    let (tx, mut rx) = tokio::sync::oneshot::channel::<()>();
    let task = tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = &mut rx => break,
                accepted = listener.accept() => {
                    let Ok((stream, _)) = accepted else { break };
                    let answer = answer.clone();
                    tokio::spawn(async move {
                        let (reader, mut writer) = stream.into_split();
                        let mut lines = BufReader::new(reader).lines();
                        if let Ok(Some(line)) = lines.next_line().await {
                            let req: Value = serde_json::from_str(&line).unwrap_or(Value::Null);
                            let resp = answer(req).await;
                            if let Ok(mut encoded) = serde_json::to_string(&resp) {
                                encoded.push('\n');
                                let _ = writer.write_all(encoded.as_bytes()).await;
                                let _ = writer.flush().await;
                            }
                        }
                    });
                }
            }
        }
    });

    Ok(Taken::Taken(HeldSocket {
        path: path.to_path_buf(),
        ino,
        shutdown: Some(tx),
        task: Some(task),
    }))
}

#[cfg(not(unix))]
pub async fn take_socket(
    _path: &Path,
    _context: &pi_rs_chord::context::Context,
    _answer: Answer,
) -> Result<Taken, SocketError> {
    Err(SocketError::Unsupported)
}

/// Asks the holder of `path` with `request` and decodes its JSON-line answer.
#[cfg(unix)]
pub async fn ask_socket<Req: Serialize, Resp: for<'de> Deserialize<'de>>(
    path: &Path,
    request: &Req,
    timeout: Duration,
) -> Reply<Resp> {
    let Ok(mut stream) = UnixStream::connect(path).await else {
        return Reply::None;
    };
    let Ok(mut encoded) = serde_json::to_string(request) else {
        return Reply::Silent;
    };
    encoded.push('\n');
    let io_fut = async {
        stream.write_all(encoded.as_bytes()).await.ok()?;
        stream.flush().await.ok()?;
        let (reader, _) = stream.into_split();
        let mut lines = BufReader::new(reader).lines();
        let line = lines.next_line().await.ok()??;
        serde_json::from_str::<Resp>(&line).ok()
    };
    match tokio::time::timeout(timeout, io_fut).await {
        Ok(Some(resp)) => Reply::Answered(resp),
        _ => Reply::Silent,
    }
}

#[cfg(not(unix))]
pub async fn ask_socket<Req: Serialize, Resp: for<'de> Deserialize<'de>>(
    _path: &Path,
    _request: &Req,
    _timeout: Duration,
) -> Reply<Resp> {
    Reply::None
}

#[cfg(test)]
mod tests {
    use super::*;
    use pi_rs_chord::context::Context;

    #[tokio::test]
    async fn take_socket_is_exclusive_and_ask_socket_round_trips() {
        let dir = tempfile::tempdir().expect("tempdir");
        let sock = dir.path().join("server.sock");
        let ctx = Context::background();
        let answer: Answer = Arc::new(|req| {
            Box::pin(async move { serde_json::json!({ "kind": "answer", "value": req }) })
        });
        let Taken::Taken(held) = take_socket(&sock, &ctx, answer.clone())
            .await
            .expect("first take")
        else {
            panic!("expected Taken");
        };
        assert!(matches!(
            take_socket(&sock, &ctx, answer).await.expect("second take"),
            Taken::Held
        ));
        let reply: Reply<ServerAnswer> = ask_socket(
            &sock,
            &ServerRequest::Command {
                name: "ping".into(),
            },
            Duration::from_secs(2),
        )
        .await;
        match reply {
            Reply::Answered(ServerAnswer::Answer { value }) => {
                assert_eq!(value["kind"], "command");
                assert_eq!(value["name"], "ping");
            }
            other => panic!("unexpected reply: {other:?}"),
        }
        held.release().await;
        assert!(!sock.exists());
    }

    #[test]
    fn check_socket_paths_rejects_overlong_paths() {
        let long = PathBuf::from("/".to_string() + &"a".repeat(100));
        assert!(matches!(
            check_socket_paths(&long),
            Err(SocketError::PathTooLong { .. })
        ));
    }

    use std::path::PathBuf;
}

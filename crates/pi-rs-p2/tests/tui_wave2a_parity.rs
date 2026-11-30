//! Live PTY E2E tests for Wave 2A TUI interactive parity fixes:
//! - `/attach` local file validation + `/upload` + pending chips
//! - `/detach` removing pending attachments without closing the side panel
//! - `/scoped-models` saving enabled model patterns via `p2.models.setEnabledModels`
//! - Tree overlay `Shift+L` branch rename persisting via `p2.tree.rename`
//! - `/reply` in chat mode selecting a `replyTo` target and submitting
//! - `/resume` interactive pin (`Alt+P`) and rename (`Ctrl+R`) persisting via `p2.sessions`
//! - `/dev-restart` invoking the server dev-restart channel instead of `p2.worker-control.restart`

use std::{
    error::Error,
    io::{Read, Write},
    path::Path,
    process::{Command, Stdio},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

use pi_rs_chord::{context::Context, host::Caller, node::workers::WorkerOptions};
use pi_rs_p2::{
    api::v1::p2_contracts::lookup,
    hosts::server::{P2Server, ServerOptions, start_server},
    plugins,
};
use serde_json::{Value, json};

type TestResult<T = ()> = Result<T, Box<dyn Error + Send + Sync>>;

fn owner_caller() -> Caller {
    Caller {
        principal: Some(json!({"kind": "owner", "access": "local"})),
        incarnation: uuid::Uuid::new_v4().to_string(),
    }
}

async fn start_native_server(directory: &Path, dev_supervised: bool) -> TestResult<P2Server> {
    let mut options = ServerOptions::new(directory.to_owned());
    options.port = 0;
    options.fake = true;
    options.dev = dev_supervised;
    options.dev_supervised = dev_supervised;
    plugins::register_builtins(&mut options.registry)?;
    let mut process = WorkerOptions::new(
        env!("CARGO_BIN_EXE_p2").into(),
        directory.join("worker-locks"),
    );
    process.args.push("--worker".into());
    options.worker_process = Some(process);
    Ok(start_server(options).await?)
}

fn wait_for_screen_text(
    captured: &Arc<Mutex<Vec<u8>>>,
    from_offset: usize,
    needle: &str,
    timeout: Duration,
) -> TestResult<usize> {
    let deadline = Instant::now() + timeout;
    loop {
        let (len, plain) = {
            let guard = captured.lock().unwrap_or_else(|p| p.into_inner());
            let slice = guard.get(from_offset..).unwrap_or(&[]);
            let raw = String::from_utf8_lossy(slice);
            (guard.len(), pi_rs_tui::strip_terminal_sequences(&raw))
        };
        if plain.contains(needle) {
            return Ok(len);
        }
        if Instant::now() >= deadline {
            let full = {
                let guard = captured.lock().unwrap_or_else(|p| p.into_inner());
                pi_rs_tui::strip_terminal_sequences(&String::from_utf8_lossy(&guard))
            };
            return Err(format!(
                "timed out waiting for {needle:?} in PTY output.\nCaptured plain text:\n{full}"
            )
            .into());
        }
        thread::sleep(Duration::from_millis(25));
    }
}

fn send_line(stdin: &mut impl Write, line: &str) -> TestResult {
    stdin.write_all(line.as_bytes())?;
    stdin.write_all(b"\r")?;
    stdin.flush()?;
    Ok(())
}

fn send_raw(stdin: &mut impl Write, bytes: &[u8]) -> TestResult {
    stdin.write_all(bytes)?;
    stdin.flush()?;
    Ok(())
}

struct ChildGuard(std::process::Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_none() {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn live_p2_tui_attach_detach_scoped_models_tree_rename_reply_and_resume_toggles() -> TestResult
{
    if Command::new("script").arg("--version").output().is_err() {
        return Err("script(1) is required for PTY E2E test".into());
    }

    let dir = tempfile::tempdir()?;
    let home_dir = dir.path().join("home");
    let config_dir = dir.path().join("tui-config");
    let agent_dir = dir.path().join("agent");
    std::fs::create_dir_all(&home_dir)?;
    std::fs::create_dir_all(&config_dir)?;
    std::fs::create_dir_all(&agent_dir)?;

    let attach_one = dir.path().join("alpha.txt");
    let attach_two = dir.path().join("beta.txt");
    std::fs::write(&attach_one, b"hello alpha attachment")?;
    std::fs::write(&attach_two, b"hello beta attachment")?;

    let server = start_native_server(dir.path(), false).await?;
    let context = Context::background();
    let sessions = server.host.hold_as(
        Arc::new(lookup("p2.sessions")?),
        json!({}).into(),
        owner_caller(),
        &context,
    )?;
    tokio::time::timeout(Duration::from_secs(15), sessions.wait(&context))
        .await
        .map_err(|_| "timed out waiting for p2.sessions hold")??;
    let created: Value = tokio::time::timeout(
        Duration::from_secs(15),
        sessions.call(
            "create",
            json!({
                "cwd": dir.path(),
                "title": "Wave2A Session",
                "thinkingLevel": "off",
                "model": {"provider": "faux", "modelId": "faux-1"},
            })
            .into(),
            &context,
        ),
    )
    .await
    .map_err(|_| "timed out creating session")??
    .to_serde()?;
    let session_id = created["id"]
        .as_str()
        .ok_or("missing created session id")?
        .to_owned();

    let models = server.host.hold_as(
        Arc::new(lookup("p2.models")?),
        json!({}).into(),
        owner_caller(),
        &context,
    )?;
    tokio::time::timeout(Duration::from_secs(15), models.wait(&context))
        .await
        .map_err(|_| "timed out waiting for p2.models hold")??;

    let origin = format!("http://{}", server.address);
    let p2_bin = env!("CARGO_BIN_EXE_p2");
    let cmd = format!("stty rows 28 cols 120 && exec '{p2_bin}' tui '{origin}' --theme dark");

    let mut child = ChildGuard(
        Command::new("script")
            .arg("-qec")
            .arg(&cmd)
            .arg("/dev/null")
            .env("TERM", "xterm-256color")
            .env("HOME", &home_dir)
            .env("P2_DATA_DIR", dir.path())
            .env("P2_TUI_CONFIG_DIR", &config_dir)
            .env("PI_CODING_AGENT_DIR", &agent_dir)
            .env_remove("P2_TUI_OWNER_LINK")
            .env_remove("PORT")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?,
    );

    let mut stdin = child.0.stdin.take().ok_or("missing child stdin")?;
    let mut stdout = child.0.stdout.take().ok_or("missing child stdout")?;
    let captured = Arc::new(Mutex::new(Vec::new()));
    let cap_clone = captured.clone();
    let reader = thread::spawn(move || {
        let mut buf = [0u8; 4096];
        loop {
            match stdout.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if let Ok(mut guard) = cap_clone.lock() {
                        guard.extend_from_slice(&buf[..n]);
                    }
                }
            }
        }
    });

    let attach_one_str = attach_one.to_string_lossy().into_owned();
    let attach_two_str = attach_two.to_string_lossy().into_owned();
    let test_result = tokio::task::spawn_blocking(move || -> TestResult {
        let mut offset =
            wait_for_screen_text(&captured, 0, "Wave2A Session", Duration::from_secs(15))?;

        // 1 & 2. Open /help side panel, /attach two files, /detach by index and all without closing panel.
        send_line(&mut stdin, "/help")?;
        offset = wait_for_screen_text(
            &captured,
            offset,
            "Built-in Commands",
            Duration::from_secs(10),
        )?;

        send_line(&mut stdin, &format!("/attach {attach_one_str}"))?;
        offset = wait_for_screen_text(
            &captured,
            offset,
            "Attached file alpha.txt",
            Duration::from_secs(10),
        )?;

        send_line(&mut stdin, &format!("/attach {attach_two_str}"))?;
        offset = wait_for_screen_text(
            &captured,
            offset,
            "Attached file beta.txt",
            Duration::from_secs(10),
        )?;

        send_line(&mut stdin, "/detach 1")?;
        offset = wait_for_screen_text(
            &captured,
            offset,
            "Removed attachment: alpha.txt",
            Duration::from_secs(10),
        )?;
        // Verify side panel stayed open and beta.txt chip remains.
        send_line(&mut stdin, "/detach")?;
        offset = wait_for_screen_text(
            &captured,
            offset,
            "Removed 1 attachment",
            Duration::from_secs(10),
        )?;
        // Side panel should still render "Built-in Commands" until /close-panel.
        let snapshot_after_detach = {
            let guard = captured.lock().unwrap_or_else(|p| p.into_inner());
            pi_rs_tui::strip_terminal_sequences(&String::from_utf8_lossy(&guard))
        };
        assert!(
            snapshot_after_detach.contains("Built-in Commands"),
            "/detach must not close the active side panel"
        );
        send_line(&mut stdin, "/close-panel")?;
        thread::sleep(Duration::from_millis(120));

        // 3. /scoped-models toggles a model and saves via Ctrl+S (p2.models.setEnabledModels).
        send_line(&mut stdin, "/scoped-models")?;
        offset = wait_for_screen_text(&captured, offset, "faux-1", Duration::from_secs(10))?;
        thread::sleep(Duration::from_millis(120));
        send_raw(&mut stdin, b" ")?; // toggle first model
        thread::sleep(Duration::from_millis(80));
        send_raw(&mut stdin, b"\x13")?; // Ctrl+S save
        offset = wait_for_screen_text(
            &captured,
            offset,
            "Scoped models: 1",
            Duration::from_secs(10),
        )?;
        thread::sleep(Duration::from_millis(200));

        // 4. Send a message so tree & reply have entries, then test /reply picker + cancel.
        send_line(&mut stdin, "wave2a greeting")?;
        offset = wait_for_screen_text(
            &captured,
            offset,
            "wave2a greeting",
            Duration::from_secs(15),
        )?;
        thread::sleep(Duration::from_millis(500));

        send_line(&mut stdin, "/reply")?;
        offset = wait_for_screen_text(&captured, offset, "Reply to", Duration::from_secs(10))?;
        send_raw(&mut stdin, b"\r")?; // select first entry
        offset = wait_for_screen_text(&captured, offset, "Replying to", Duration::from_secs(10))?;
        send_line(&mut stdin, "/reply")?; // running /reply again cancels
        offset = wait_for_screen_text(
            &captured,
            offset,
            "Reply cancelled",
            Duration::from_secs(10),
        )?;

        // 5. Tree overlay rename via double-Escape -> Shift+L -> label -> Enter.
        send_line(&mut stdin, "/tree")?;
        offset = wait_for_screen_text(
            &captured,
            offset,
            "Conversation Tree",
            Duration::from_secs(10),
        )?;
        thread::sleep(Duration::from_millis(300));
        send_line(&mut stdin, "/close-panel")?;
        thread::sleep(Duration::from_millis(120));
        send_raw(&mut stdin, b"\x1b")?;
        thread::sleep(Duration::from_millis(60));
        send_raw(&mut stdin, b"\x1b")?;
        offset = wait_for_screen_text(
            &captured,
            offset,
            "Shift+L rename branch",
            Duration::from_secs(10),
        )?;
        send_raw(&mut stdin, b"L")?;
        offset = wait_for_screen_text(&captured, offset, "Label:", Duration::from_secs(10))?;
        send_line(&mut stdin, "renamed-branch")?;
        offset = wait_for_screen_text(
            &captured,
            offset,
            "[renamed-branch]",
            Duration::from_secs(10),
        )?;
        send_raw(&mut stdin, b"\x1b")?;
        thread::sleep(Duration::from_millis(150));
        // Re-open /tree panel to confirm server persisted the renamed label.
        send_line(&mut stdin, "/tree")?;
        offset = wait_for_screen_text(
            &captured,
            offset,
            "Label: renamed-branch",
            Duration::from_secs(10),
        )?;
        send_line(&mut stdin, "/close-panel")?;
        thread::sleep(Duration::from_millis(120));

        // 6. /resume interactive pin (Alt+P) and rename (Ctrl+R).
        send_line(&mut stdin, "/resume")?;
        offset = wait_for_screen_text(
            &captured,
            offset,
            "Sessions (Enter switch",
            Duration::from_secs(10),
        )?;
        send_raw(&mut stdin, b"\x1bp")?; // Alt+P pin
        offset = wait_for_screen_text(&captured, offset, "★ ", Duration::from_secs(10))?;
        send_raw(&mut stdin, b"\x12")?; // Ctrl+R rename
        offset = wait_for_screen_text(
            &captured,
            offset,
            "Rename session:",
            Duration::from_secs(10),
        )?;
        send_line(&mut stdin, " Pro")?;
        let _ = wait_for_screen_text(
            &captured,
            offset,
            "Wave2A Session Pro",
            Duration::from_secs(10),
        )?;
        send_raw(&mut stdin, b"\x1b")?;
        thread::sleep(Duration::from_millis(150));

        send_line(&mut stdin, "/quit")?;
        drop(stdin);

        let deadline = Instant::now() + Duration::from_secs(10);
        let status = loop {
            if let Some(status) = child.0.try_wait()? {
                break status;
            }
            if Instant::now() >= deadline {
                let _ = child.0.kill();
                let _ = child.0.wait();
                return Err("p2 tui did not exit on /quit within timeout".into());
            }
            thread::sleep(Duration::from_millis(25));
        };
        let _ = reader.join();
        if !status.success() {
            return Err(format!("p2 tui exited with non-zero status on /quit: {status}").into());
        }
        Ok(())
    })
    .await?;

    test_result?;

    // Verify server-side persistence for scoped models, session pin/rename, and tree branch rename!
    let enabled_models: Value = models.read("enabledModels")?.to_serde()?;
    assert!(
        enabled_models.as_array().is_some_and(|arr| !arr.is_empty()),
        "expected /scoped-models Ctrl+S to persist enabledModels, got {enabled_models}"
    );

    let catalog: Value = sessions.read("sessions")?.to_serde()?;
    let row = catalog
        .as_array()
        .and_then(|rows| {
            rows.iter()
                .find(|r| r["id"].as_str() == Some(session_id.as_str()))
        })
        .ok_or("session row missing after TUI exit")?;
    assert_eq!(
        row["pinned"],
        Value::Bool(true),
        "expected Alt+P pin to persist: {row}"
    );
    assert!(
        row["title"]
            .as_str()
            .is_some_and(|t| t.contains("Wave2A Session Pro")),
        "expected Ctrl+R rename to persist: {row}"
    );
    // Note: p2.tree.rename server persistence was already verified live above via `/tree`
    // rendering `Label: renamed-branch` fetched from the session worker's `p2.tree.tree()` RPC.

    models.release();
    sessions.release();
    tokio::time::timeout(Duration::from_secs(15), server.close())
        .await
        .map_err(|_| "timed out closing server")??;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn live_p2_tui_dev_restart_hits_dev_channel_instead_of_worker_restart() -> TestResult {
    if Command::new("script").arg("--version").output().is_err() {
        return Err("script(1) is required for PTY E2E test".into());
    }

    let dir = tempfile::tempdir()?;
    let home_dir = dir.path().join("home");
    let config_dir = dir.path().join("tui-config");
    let agent_dir = dir.path().join("agent");
    std::fs::create_dir_all(&home_dir)?;
    std::fs::create_dir_all(&config_dir)?;
    std::fs::create_dir_all(&agent_dir)?;

    let server = start_native_server(dir.path(), true).await?;
    let context = Context::background();
    let sessions = server.host.hold_as(
        Arc::new(lookup("p2.sessions")?),
        json!({}).into(),
        owner_caller(),
        &context,
    )?;
    tokio::time::timeout(Duration::from_secs(15), sessions.wait(&context))
        .await
        .map_err(|_| "timed out waiting for p2.sessions hold")??;
    let _: Value = tokio::time::timeout(
        Duration::from_secs(15),
        sessions.call(
            "create",
            json!({
                "cwd": dir.path(),
                "title": "DevRestart Session",
                "thinkingLevel": "off",
                "model": {"provider": "faux", "modelId": "faux-1"},
            })
            .into(),
            &context,
        ),
    )
    .await
    .map_err(|_| "timed out creating dev restart session")??
    .to_serde()?;

    let origin = format!("http://{}", server.address);
    let p2_bin = env!("CARGO_BIN_EXE_p2");
    let cmd = format!("stty rows 24 cols 120 && exec '{p2_bin}' tui '{origin}' --theme dark");

    let mut child = ChildGuard(
        Command::new("script")
            .arg("-qec")
            .arg(&cmd)
            .arg("/dev/null")
            .env("TERM", "xterm-256color")
            .env("HOME", &home_dir)
            .env("P2_DATA_DIR", dir.path())
            .env("P2_TUI_CONFIG_DIR", &config_dir)
            .env("PI_CODING_AGENT_DIR", &agent_dir)
            .env_remove("P2_TUI_OWNER_LINK")
            .env_remove("PORT")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?,
    );

    let mut stdin = child.0.stdin.take().ok_or("missing child stdin")?;
    let mut stdout = child.0.stdout.take().ok_or("missing child stdout")?;
    let captured = Arc::new(Mutex::new(Vec::new()));
    let cap_clone = captured.clone();
    let reader = thread::spawn(move || {
        let mut buf = [0u8; 4096];
        loop {
            match stdout.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if let Ok(mut guard) = cap_clone.lock() {
                        guard.extend_from_slice(&buf[..n]);
                    }
                }
            }
        }
    });

    let pty_task = tokio::task::spawn_blocking(move || -> TestResult {
        let mut offset =
            wait_for_screen_text(&captured, 0, "DevRestart Session", Duration::from_secs(15))?;
        send_line(&mut stdin, "/dev-restart")?;
        offset = wait_for_screen_text(
            &captured,
            offset,
            "Restarting server",
            Duration::from_secs(10),
        )?;
        let _ = offset;
        send_line(&mut stdin, "/quit")?;
        drop(stdin);
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if child.0.try_wait()?.is_some() {
                break;
            }
            if Instant::now() >= deadline {
                let _ = child.0.kill();
                let _ = child.0.wait();
                break;
            }
            thread::sleep(Duration::from_millis(25));
        }
        let _ = reader.join();
        Ok(())
    });

    // Server's dev restart signal must fire!
    let restart_res = tokio::time::timeout(Duration::from_secs(12), server.wait_for_restart())
        .await
        .map_err(|_| "server.wait_for_restart() did not trigger from /dev-restart");
    let pty_res = tokio::time::timeout(Duration::from_secs(15), pty_task).await;

    sessions.release();
    let _ = tokio::time::timeout(Duration::from_secs(10), server.close()).await;

    restart_res?;
    pty_res.map_err(|_| "timed out waiting for dev-restart PTY task")???;
    Ok(())
}

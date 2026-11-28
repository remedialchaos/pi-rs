use std::cell::RefCell;
use std::io;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use pi_rs_tui::Terminal;
use pi_rs_tui::tui::{
    CURSOR_MARKER, Component, ComponentRef, OverlayAnchor, OverlayOptions, SizeValue, Tui,
};
use pi_rs_tui::tui_main_screen::TuiMainScreen;

mod support;
use support::VirtualTerminal;

struct TextLines(Vec<String>);
impl Component for TextLines {
    fn render(&self, _width: usize) -> Vec<String> {
        self.0.clone()
    }
}

fn new_tui() -> (TuiMainScreen, Arc<Mutex<vt100::Parser>>) {
    let terminal = VirtualTerminal::new(4, 16);
    let parser = terminal.parser.clone();
    (TuiMainScreen::new(terminal, true, None), parser)
}

#[test]
fn updates_above_the_cursor_and_erases_disappearing_rows() -> io::Result<()> {
    let (mut tui, parser) = new_tui();
    let lines = Rc::new(RefCell::new(TextLines(vec![
        "heading".into(),
        format!("$ hi{CURSOR_MARKER}"),
        "status".into(),
    ])));
    tui.base
        .content
        .add_child(ComponentRef::from_shared(lines.clone()));
    tui.render_now(false)?;
    {
        let parser = parser
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        assert_eq!(parser.screen().contents(), "heading\n$ hi\nstatus");
        assert_eq!(parser.screen().cursor_position(), (1, 4));
    }
    {
        let mut lines = lines.borrow_mut();
        lines.0[0] = "new".into();
        lines.0.pop();
    }
    tui.render_now(false)?;
    let parser = parser
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    assert_eq!(parser.screen().contents(), "new\n$ hi");
    assert_eq!(parser.screen().cursor_position(), (1, 4));
    Ok(())
}

#[test]
fn closing_an_overlay_restores_a_split_wide_character() -> io::Result<()> {
    let (mut tui, parser) = new_tui();
    tui.base
        .content
        .add_child(ComponentRef::new(TextLines(vec!["字123".into()])));
    tui.render_now(false)?;
    let overlay = tui.base.show_overlay(
        ComponentRef::new(TextLines(vec!["x".into()])),
        OverlayOptions {
            anchor: OverlayAnchor::TopLeft,
            width: Some(SizeValue::Cells(1)),
            col: Some(SizeValue::Cells(1)),
            ..Default::default()
        },
    );
    tui.render_now(false)?;
    {
        let parser = parser
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        assert!(parser.screen().contents().starts_with(" x123"));
    }
    tui.base.hide_overlay(overlay);
    tui.render_now(false)?;
    let parser = parser
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    assert_eq!(parser.screen().contents(), "字123");
    Ok(())
}

#[test]
fn differential_frames_match_upstream_xterm_viewports() -> io::Result<()> {
    use serde_json::Value;
    for fixture in include_str!("fixtures/main.jsonl").lines() {
        let trace: Value = serde_json::from_str(fixture).map_err(io::Error::other)?;
        let missing = || io::Error::other("malformed main-screen fixture");
        let dimension = |value: &Value| {
            value
                .as_u64()
                .and_then(|n| u16::try_from(n).ok())
                .ok_or_else(missing)
        };
        let rows = dimension(&trace["rows"])?;
        let cols = dimension(&trace["cols"])?;
        let terminal = VirtualTerminal::new(rows, cols);
        let parser = terminal.parser.clone();
        let mut tui = TuiMainScreen::new(terminal, true, None);
        let lines = Rc::new(RefCell::new(TextLines(Vec::new())));
        tui.base
            .content
            .add_child(ComponentRef::from_shared(lines.clone()));
        tui.start()?;
        tui.render_now(false)?;
        for (i, frame) in trace["frames"]
            .as_array()
            .ok_or_else(missing)?
            .iter()
            .enumerate()
        {
            lines.borrow_mut().0 = frame["lines"]
                .as_array()
                .ok_or_else(missing)?
                .iter()
                .map(|line| line.as_str().map(str::to_owned).ok_or_else(missing))
                .collect::<io::Result<_>>()?;
            tui.render_now(false)?;
            let terminal = parser
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let screen = terminal.screen();
            let actual = screen.rows(0, cols).collect::<Vec<_>>();
            let expected = frame["visible"]
                .as_array()
                .ok_or_else(missing)?
                .iter()
                .map(|line| line.as_str().ok_or_else(missing))
                .collect::<io::Result<Vec<_>>>()?;
            assert_eq!(actual, expected, "trace {:?}, frame {i}", trace["name"]);
            if let Some(cursor) = frame.get("cursor") {
                assert_eq!(
                    screen.cursor_position(),
                    (dimension(&cursor["y"])?, dimension(&cursor["x"])?)
                );
            }
        }
    }
    Ok(())
}

struct CountingTerminal {
    inner: VirtualTerminal,
    stops: Arc<AtomicUsize>,
}

impl Terminal for CountingTerminal {
    fn width(&self) -> usize {
        self.inner.width()
    }
    fn height(&self) -> usize {
        self.inner.height()
    }
    fn write(&mut self, data: &str) {
        self.inner.write(data);
    }
    fn read_available(&mut self) -> Vec<u8> {
        self.inner.read_available()
    }
    fn is_tty(&self) -> bool {
        self.inner.is_tty()
    }
    fn stop_session(&mut self) -> io::Result<()> {
        self.stops.fetch_add(1, Ordering::SeqCst);
        self.inner.stop_session()
    }
}

struct TempCrashDir(PathBuf);

impl TempCrashDir {
    fn new() -> io::Result<Self> {
        static NEXT_ID: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "pi-tui-crash-{}-{}",
            std::process::id(),
            NEXT_ID.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir_all(&dir)?;
        Ok(Self(dir))
    }
}

impl Drop for TempCrashDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn reports_width_error_and_stops_terminal_when_crash_dump_cannot_be_written() -> io::Result<()> {
    let crash_dir = TempCrashDir::new()?;
    // A regular file where the log directory should be makes the dump fail to write.
    let log_directory = crash_dir.0.join("not-a-directory");
    std::fs::write(&log_directory, "")?;

    let stops = Arc::new(AtomicUsize::new(0));
    let terminal = CountingTerminal {
        inner: VirtualTerminal::new(10, 40),
        stops: stops.clone(),
    };
    let mut tui = TuiMainScreen::new(terminal, false, Some(log_directory));
    let lines = Rc::new(RefCell::new(TextLines(vec!["ok".into()])));
    tui.base
        .content
        .add_child(ComponentRef::from_shared(lines.clone()));
    tui.start()?;
    tui.render_now(false)?;

    lines.borrow_mut().0 = vec!["ok".into(), "x".repeat(60)];
    let error = tui
        .render_now(false)
        .expect_err("over-wide line must fail render");
    let message = error.to_string();
    assert!(message.contains("exceeds terminal width"), "{message}");
    assert!(
        message.contains("Could not write debug log to "),
        "{message}"
    );
    assert_eq!(stops.load(Ordering::SeqCst), 1);

    // Writable log directory still writes the debug log and stops the terminal once.
    let writable_dir = crash_dir.0.join("logs");
    let writable_stops = Arc::new(AtomicUsize::new(0));
    let mut writable_tui = TuiMainScreen::new(
        CountingTerminal {
            inner: VirtualTerminal::new(10, 40),
            stops: writable_stops.clone(),
        },
        false,
        Some(writable_dir.clone()),
    );
    let writable_lines = Rc::new(RefCell::new(TextLines(vec!["ok".into()])));
    writable_tui
        .base
        .content
        .add_child(ComponentRef::from_shared(writable_lines.clone()));
    writable_tui.start()?;
    writable_tui.render_now(false)?;
    writable_lines.borrow_mut().0 = vec!["ok".into(), "x".repeat(60)];
    let error = writable_tui
        .render_now(false)
        .expect_err("over-wide line must fail render");
    let message = error.to_string();
    assert!(message.contains("exceeds terminal width"), "{message}");
    assert!(message.contains("Debug log written to: "), "{message}");
    assert!(writable_dir.join("pi-tui-crash.log").is_file());
    assert_eq!(writable_stops.load(Ordering::SeqCst), 1);
    Ok(())
}

#[test]
fn kitty_append_reserves_rows_without_erasing_scrollback() -> io::Result<()> {
    struct Capture(Arc<Mutex<String>>);
    impl Terminal for Capture {
        fn width(&self) -> usize {
            20
        }
        fn height(&self) -> usize {
            4
        }
        fn is_tty(&self) -> bool {
            true
        }
        fn read_available(&mut self) -> Vec<u8> {
            Vec::new()
        }
        fn write(&mut self, data: &str) {
            self.0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push_str(data);
        }
    }
    let output = Arc::new(Mutex::new(String::new()));
    let mut tui = TuiMainScreen::new(Capture(output.clone()), true, None);
    let lines = Rc::new(RefCell::new(TextLines(vec![
        "a".into(),
        "b".into(),
        "c".into(),
    ])));
    tui.base
        .content
        .add_child(ComponentRef::from_shared(lines.clone()));
    tui.render_now(false)?;
    output
        .lock()
        .map_err(|_| io::Error::other("output lock poisoned"))?
        .clear();
    let image = "\x1b_Ga=T,i=8,r=3,c=3;YQ==\x1b\\";
    lines
        .borrow_mut()
        .0
        .extend([image.into(), String::new(), String::new()]);
    tui.render_now(false)?;
    let frame = std::mem::take(
        &mut *output
            .lock()
            .map_err(|_| io::Error::other("output lock poisoned"))?,
    );
    assert!(
        !frame.contains("\x1b[2J") && !frame.contains("\x1b[3J"),
        "{frame:?}"
    );
    assert!(
        frame.contains(&format!("\r\n\x1b[2K\r\n\x1b[2K\x1b[2A{image}")),
        "{frame:?}"
    );
    lines.borrow_mut().0.push("after".into());
    tui.render_now(false)?;
    let next = std::mem::take(
        &mut *output
            .lock()
            .map_err(|_| io::Error::other("output lock poisoned"))?,
    );
    assert!(next.contains("after") && !next.contains("\x1b[3J"));
    Ok(())
}

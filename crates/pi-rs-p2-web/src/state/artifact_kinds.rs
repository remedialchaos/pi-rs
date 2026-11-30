//! Artifact kinds contributed by plugins (upstream `artifact-kinds.ts`).

use indexmap::IndexMap;
use serde_json::{Value, json};
use std::collections::HashMap;

/// Maximum serialized JSON byte size for artifact state (`256 KiB`, matching upstream `MAX_ARTIFACT_STATE`).
pub const MAX_ARTIFACT_STATE: usize = 256 * 1024;
/// Upstream postMessage channel name used by injected `window.p2view` bridge.
pub const ARTIFACT_VIEW_CHANNEL: &str = "p2-view";
/// Upstream postMessage channel name used by iframe diagnostics (`size`, `error`, `csp`, `webgl`, `warn`).
pub const ARTIFACT_DIAGNOSTIC_CHANNEL: &str = "p2-artifact-diagnostic";
/// Alternate protocol channel name (`p2.artifact`) accepted for bridge compatibility.
pub const ARTIFACT_PROTOCOL_CHANNEL: &str = "p2.artifact";
/// Clamped bounds for iframe resize heights (CSS pixels).
pub const MIN_ARTIFACT_FRAME_HEIGHT: u32 = 48;
pub const MAX_ARTIFACT_FRAME_HEIGHT: u32 = 2400;

/// One item as the artifacts sheet lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArtifactItem {
    pub id: String,
    pub title: String,
    /// When the item last changed, in milliseconds.
    pub updated: u64,
}

/// An artifact kind descriptor. Hooks are host-provided data; the registry keeps insertion
/// order so a sheet lists kinds in contribution order (upstream `keyedRegistry`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArtifactKind {
    pub title: String,
    pub view: String,
    /// A short label for the button; `None` while loading.
    pub count: Option<usize>,
    /// Whether this person may remove an item (host decides).
    pub removable: bool,
}

/// The artifact kinds by kind, in contribution order.
#[derive(Clone, Debug, Default)]
pub struct ArtifactKinds(IndexMap<String, ArtifactKind>);

impl ArtifactKinds {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&mut self, kind: impl Into<String>, value: ArtifactKind) {
        self.0.insert(kind.into(), value);
    }

    pub fn get(&self, kind: &str) -> Option<&ArtifactKind> {
        self.0.get(kind)
    }

    pub fn kinds(&self) -> impl Iterator<Item = (&str, &ArtifactKind)> {
        self.0.iter().map(|(key, value)| (key.as_str(), value))
    }
}

/// Retains recently read artifact text versions per artifact ID so a reader's view neither
/// blanks with a spinner nor loses its scroll position, and version `v` can diff against `v - 1`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ArtifactTextCache {
    pub key: String,
    pub value: Option<String>,
    pub error: Option<String>,
    versions: HashMap<(String, u64), String>,
}

impl ArtifactTextCache {
    pub fn update(&mut self, id: &str, version: u64, value: String) {
        self.key = format!("{id}@{version}");
        self.versions
            .insert((id.to_owned(), version), value.clone());
        self.value = Some(value);
        self.error = None;
    }

    pub fn record_version(&mut self, id: &str, version: u64, value: String) {
        self.versions.insert((id.to_owned(), version), value);
    }

    pub fn get_version(&self, id: &str, version: u64) -> Option<&str> {
        self.versions
            .get(&(id.to_owned(), version))
            .map(String::as_str)
    }

    /// Returns cached content for version `current_version - 1`, or `None` for v1 or uncached.
    pub fn previous_for(&self, id: &str, current_version: u64) -> Option<&str> {
        if current_version <= 1 {
            return None;
        }
        self.get_version(id, current_version - 1)
    }

    pub fn visible_for(&self, id: &str) -> Option<&str> {
        let prefix = format!("{id}@");
        self.key
            .starts_with(&prefix)
            .then_some(self.value.as_deref())
            .flatten()
    }
}

/// Validated message received from a sandboxed HTML artifact iframe over `window.postMessage`.
#[derive(Clone, Debug, PartialEq)]
pub enum ArtifactBridgeMessage {
    /// Iframe bridge script initialized and is ready to receive initial state.
    Hello,
    /// Iframe requested saving updated JSON state (`set-state` / `state`).
    SetState { state: Value },
    /// Iframe reported a runtime, CSP, or WebGL error.
    Error { level: String, message: String },
    /// Iframe emitted a console log line.
    Log { level: String, text: String },
    /// Iframe answered an `eval` request (`eval-result` / `eval`).
    EvalResult {
        id: String,
        ok: bool,
        value: Option<Value>,
        error: Option<String>,
    },
    /// Iframe reported its rendered content height (`size` / `resize`).
    Resize { height: u32 },
    /// Iframe requested opening another artifact (`open`).
    Open {
        id: String,
        kind: Option<String>,
        title: Option<String>,
    },
    /// Iframe reported a structured view selection (`select`).
    Select { summary: String, data: Value },
    /// Iframe reported highlighted text (`text-selection`).
    TextSelection { text: String },
    /// Iframe answered a `describe` region query (`region`).
    Region { id: String, text: String },
}

/// Checks whether a `MessageEvent.origin` is permitted for a sandboxed artifact iframe.
///
/// Sandboxed iframes without `allow-same-origin` have an opaque origin serialized as `"null"`.
/// Same-origin frames match `page_origin`. Any other non-empty third-party origin is rejected.
pub fn is_allowed_artifact_origin(event_origin: &str, page_origin: &str) -> bool {
    event_origin == "null" || (!page_origin.is_empty() && event_origin == page_origin)
}

/// Checks whether serialized artifact state fits within [`MAX_ARTIFACT_STATE`].
pub fn is_within_state_limit(state: &Value) -> bool {
    serde_json::to_string(state).is_ok_and(|json| json.len() <= MAX_ARTIFACT_STATE)
}

/// Parses an untrusted `postMessage` JSON payload from an artifact iframe into a typed bridge event.
///
/// Accepts upstream's `p2-view` and `p2-artifact-diagnostic` channels as well as `p2.artifact`.
pub fn parse_artifact_bridge_message(val: &Value) -> Option<ArtifactBridgeMessage> {
    let obj = val.as_object()?;
    let channel = obj.get("channel")?.as_str()?;

    if channel == ARTIFACT_DIAGNOSTIC_CHANNEL {
        let level = obj.get("level").and_then(Value::as_str).unwrap_or("");
        let msg = obj
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("")
            .chars()
            .take(4000)
            .collect::<String>();
        return match level {
            "size" => {
                let raw = obj.get("height").and_then(Value::as_f64)?;
                if !raw.is_finite() || raw <= 0.0 {
                    return None;
                }
                let height = (raw.round() as u32)
                    .clamp(MIN_ARTIFACT_FRAME_HEIGHT, MAX_ARTIFACT_FRAME_HEIGHT);
                Some(ArtifactBridgeMessage::Resize { height })
            }
            "error" | "csp" | "webgl" => Some(ArtifactBridgeMessage::Error {
                level: level.to_owned(),
                message: msg,
            }),
            "warn" => Some(ArtifactBridgeMessage::Log {
                level: "warn".to_owned(),
                text: msg,
            }),
            _ => None,
        };
    }

    if channel != ARTIFACT_VIEW_CHANNEL && channel != ARTIFACT_PROTOCOL_CHANNEL {
        return None;
    }

    let msg_type = obj.get("type")?.as_str()?;
    match msg_type {
        "hello" => Some(ArtifactBridgeMessage::Hello),
        "set-state" | "state" => Some(ArtifactBridgeMessage::SetState {
            state: obj.get("state").cloned().unwrap_or(Value::Null),
        }),
        "error" => {
            let level = obj
                .get("level")
                .and_then(Value::as_str)
                .unwrap_or("error")
                .chars()
                .take(16)
                .collect();
            let message = obj
                .get("message")
                .or_else(|| obj.get("error"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .chars()
                .take(4000)
                .collect();
            Some(ArtifactBridgeMessage::Error { level, message })
        }
        "log" => {
            let level = obj
                .get("level")
                .and_then(Value::as_str)
                .unwrap_or("log")
                .chars()
                .take(16)
                .collect();
            let text = obj
                .get("text")
                .or_else(|| obj.get("message"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .chars()
                .take(4000)
                .collect();
            Some(ArtifactBridgeMessage::Log { level, text })
        }
        "eval-result" | "eval" => {
            let id = obj.get("id").and_then(Value::as_str)?.to_owned();
            let ok = obj.get("ok").and_then(Value::as_bool).unwrap_or(false);
            let value = ok.then(|| obj.get("value").cloned().unwrap_or(Value::Null));
            let error = (!ok).then(|| {
                obj.get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("The code failed")
                    .chars()
                    .take(4000)
                    .collect()
            });
            Some(ArtifactBridgeMessage::EvalResult {
                id,
                ok,
                value,
                error,
            })
        }
        "resize" | "size" => {
            let raw = obj.get("height").and_then(Value::as_f64)?;
            if !raw.is_finite() || raw <= 0.0 {
                return None;
            }
            let height =
                (raw.round() as u32).clamp(MIN_ARTIFACT_FRAME_HEIGHT, MAX_ARTIFACT_FRAME_HEIGHT);
            Some(ArtifactBridgeMessage::Resize { height })
        }
        "open" => {
            let id = obj.get("id").and_then(Value::as_str)?.trim();
            if id.is_empty() || id.len() > 64 {
                return None;
            }
            let kind = obj.get("kind").and_then(Value::as_str).map(str::to_owned);
            let title = obj.get("title").and_then(Value::as_str).map(str::to_owned);
            Some(ArtifactBridgeMessage::Open {
                id: id.to_owned(),
                kind,
                title,
            })
        }
        "select" => {
            let summary = obj
                .get("summary")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .chars()
                .take(2000)
                .collect();
            let data = obj.get("data").cloned().unwrap_or(Value::Null);
            Some(ArtifactBridgeMessage::Select { summary, data })
        }
        "text-selection" => {
            let text = obj
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or("")
                .chars()
                .take(4000)
                .collect();
            Some(ArtifactBridgeMessage::TextSelection { text })
        }
        "region" => {
            let id = obj.get("id").and_then(Value::as_str)?.to_owned();
            let text = obj
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or("")
                .chars()
                .take(4000)
                .collect();
            Some(ArtifactBridgeMessage::Region { id, text })
        }
        _ => None,
    }
}

/// Builds a host-to-iframe `state` bridge message (`p2-view` protocol).
pub fn encode_host_to_frame_state(state: &Value, from: &str, read_only: bool) -> Value {
    json!({
        "channel": ARTIFACT_VIEW_CHANNEL,
        "type": "state",
        "state": state,
        "from": from,
        "readOnly": read_only,
    })
}

/// Builds a host-to-iframe `eval` bridge message (`p2-view` protocol).
pub fn encode_host_to_frame_eval(id: &str, code: &str) -> Value {
    json!({
        "channel": ARTIFACT_VIEW_CHANNEL,
        "type": "eval",
        "id": id,
        "code": code,
    })
}

/// An inline HTML, SVG, or Markdown artifact card rendered inside a chat message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InlineArtifactBlock {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub version: u64,
    /// Inline source content when embedded directly in message text or tool output.
    pub content: Option<String>,
}

/// Extracts inline HTML, SVG, and Markdown artifacts from an assistant message's text
/// and tool call results (such as `artifact_show`, `artifact_write`, `artifact_edit`,
/// or explicit `<artifact ...>` / fenced ```` ```artifact-html ```` / ```` ```svg ```` blocks).
pub fn extract_inline_artifacts(
    text: &str,
    tool_outputs: &[(&str, &str)],
) -> Vec<InlineArtifactBlock> {
    let mut out = Vec::new();
    let mut seen_ids = std::collections::HashSet::new();

    // 1. Artifact tool outputs (`artifact_show`, `artifact_write`, `artifact_edit`).
    for (tool_name, output) in tool_outputs {
        if !matches!(
            *tool_name,
            "artifact_show" | "artifact_write" | "artifact_edit"
        ) {
            continue;
        }
        if let Ok(val) = serde_json::from_str::<Value>(output) {
            let summary = val.get("summary").unwrap_or(&val);
            if let Some(id) = summary.get("id").and_then(Value::as_str)
                && seen_ids.insert(id.to_owned())
            {
                let kind = summary
                    .get("kind")
                    .and_then(Value::as_str)
                    .unwrap_or("html")
                    .to_owned();
                let title = summary
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or(id)
                    .to_owned();
                let version = summary
                    .get("version")
                    .and_then(Value::as_u64)
                    .or_else(|| val.get("version").and_then(Value::as_u64))
                    .unwrap_or(1);
                let content = val
                    .get("content")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                out.push(InlineArtifactBlock {
                    id: id.to_owned(),
                    kind,
                    title,
                    version,
                    content,
                });
            }
        }
    }

    // 2. Explicit inline artifact fenced blocks: ```artifact-html, ```artifact-svg, ```artifact-md, or ```svg.
    let mut lines = text.lines().enumerate().peekable();
    let mut fence_idx = 0usize;
    while let Some((_, line)) = lines.next() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix("```") else {
            continue;
        };
        let lang = rest.trim().to_ascii_lowercase();
        let kind = match lang.as_str() {
            "artifact-html" | "html-artifact" => Some("html"),
            "artifact-svg" | "svg" => Some("svg"),
            "artifact-md" | "md-artifact" => Some("md"),
            _ => None,
        };
        let Some(kind) = kind else {
            continue;
        };
        let mut body = Vec::new();
        for (_, inner) in lines.by_ref() {
            if inner.trim() == "```" {
                break;
            }
            body.push(inner);
        }
        let content = body.join("\n");
        if !content.trim().is_empty() {
            fence_idx += 1;
            let id = format!("inline-{kind}-{fence_idx}");
            if seen_ids.insert(id.clone()) {
                let title = match kind {
                    "html" => "HTML Artifact",
                    "svg" => "SVG Artifact",
                    _ => "Markdown Artifact",
                };
                out.push(InlineArtifactBlock {
                    id,
                    kind: kind.to_owned(),
                    title: title.to_owned(),
                    version: 1,
                    content: Some(content),
                });
            }
        }
    }

    out
}

/// Measured block metadata captured from a rendered Markdown artifact pane.
#[derive(Clone, Debug, PartialEq)]
pub struct BlockSnapshot {
    pub tag: String,
    pub text: String,
    pub top: f64,
    pub bottom: f64,
}

/// A block identified by its tag and trimmed text, its occurrence index, and viewport offset.
#[derive(Clone, Debug, PartialEq)]
pub struct BlockPlace {
    pub key: String,
    pub index: usize,
    pub offset: f64,
}

/// Reader's scroll position anchored to the top visible block and preceding heading.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ReadingPlace {
    pub scroll_top: f64,
    pub top: Option<BlockPlace>,
    pub heading: Option<BlockPlace>,
}

pub fn block_key(tag: &str, text: &str) -> String {
    format!("{}\n{}", tag.to_ascii_uppercase(), text.trim())
}

pub fn is_heading_tag(tag: &str) -> bool {
    matches!(
        tag.to_ascii_uppercase().as_str(),
        "H1" | "H2" | "H3" | "H4" | "H5" | "H6"
    )
}

/// Captures the first block extending below `pane_top + 1` and the nearest heading at or above it.
pub fn capture_reading_place(
    scroll_top: f64,
    pane_top: f64,
    blocks: &[BlockSnapshot],
) -> ReadingPlace {
    let Some(at) = blocks.iter().position(|b| b.bottom > pane_top + 1.0) else {
        return ReadingPlace {
            scroll_top,
            top: None,
            heading: None,
        };
    };
    let placed = |index: usize| {
        let target = &blocks[index];
        let key = block_key(&target.tag, &target.text);
        let occ = blocks[..index]
            .iter()
            .filter(|other| block_key(&other.tag, &other.text) == key)
            .count();
        BlockPlace {
            key,
            index: occ,
            offset: target.top - pane_top,
        }
    };
    let heading = (0..=at)
        .rfind(|&idx| is_heading_tag(&blocks[idx].tag))
        .map(placed);
    ReadingPlace {
        scroll_top,
        top: Some(placed(at)),
        heading,
    }
}

/// Computes the `scrollTop` delta needed after a new Markdown version renders to keep the
/// reader's anchored block (or preceding heading) at its visual position.
pub fn compute_scroll_delta(
    place: &ReadingPlace,
    current_scroll_top: f64,
    pane_top: f64,
    blocks: &[BlockSnapshot],
) -> Option<f64> {
    let scrolled = current_scroll_top - place.scroll_top;
    for wanted in [&place.top, &place.heading].into_iter().flatten() {
        let found = blocks
            .iter()
            .filter(|b| block_key(&b.tag, &b.text) == wanted.key)
            .nth(wanted.index);
        if let Some(block) = found {
            let delta = (block.top - pane_top) - (wanted.offset - scrolled);
            if delta.abs() >= 1.0 {
                return Some(delta);
            }
            return None;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind(title: &str, view: &str) -> ArtifactKind {
        ArtifactKind {
            title: title.into(),
            view: view.into(),
            count: None,
            removable: false,
        }
    }

    #[test]
    fn kinds_keep_contribution_order() {
        let mut kinds = ArtifactKinds::new();
        kinds.register("html", kind("Pages", "html"));
        kinds.register("board", kind("Boards", "board"));
        assert_eq!(
            kinds.kinds().map(|(key, _)| key).collect::<Vec<_>>(),
            vec!["html", "board"]
        );
        assert_eq!(kinds.get("board").map(|k| k.view.as_str()), Some("board"));
    }

    #[test]
    fn reading_place_preserves_scroll_across_insertions_above_and_falls_back_to_heading() {
        let old_blocks = vec![
            BlockSnapshot {
                tag: "H1".into(),
                text: "Section A".into(),
                top: -120.0,
                bottom: -80.0,
            },
            BlockSnapshot {
                tag: "P".into(),
                text: "Target paragraph".into(),
                top: 10.0,
                bottom: 50.0,
            },
        ];
        let place = capture_reading_place(200.0, 0.0, &old_blocks);

        // Agent inserts text above: Section A and Target paragraph shift down by 140px.
        let new_blocks = vec![
            BlockSnapshot {
                tag: "P".into(),
                text: "Inserted preamble".into(),
                top: 0.0,
                bottom: 140.0,
            },
            BlockSnapshot {
                tag: "H1".into(),
                text: "Section A".into(),
                top: 20.0,
                bottom: 60.0,
            },
            BlockSnapshot {
                tag: "P".into(),
                text: "Target paragraph".into(),
                top: 150.0,
                bottom: 190.0,
            },
        ];
        let delta = compute_scroll_delta(&place, 200.0, 0.0, &new_blocks);
        assert_eq!(delta, Some(140.0));

        // If the target paragraph was edited away, anchor falls back to Section A heading.
        let edited_blocks = vec![
            BlockSnapshot {
                tag: "P".into(),
                text: "Inserted preamble".into(),
                top: 0.0,
                bottom: 140.0,
            },
            BlockSnapshot {
                tag: "H1".into(),
                text: "Section A".into(),
                top: 20.0,
                bottom: 60.0,
            },
            BlockSnapshot {
                tag: "P".into(),
                text: "Rewritten paragraph".into(),
                top: 150.0,
                bottom: 190.0,
            },
        ];
        let fallback_delta = compute_scroll_delta(&place, 200.0, 0.0, &edited_blocks);
        assert_eq!(fallback_delta, Some(140.0));

        let mut cache = ArtifactTextCache::default();
        cache.update("doc-1", 1, "v1 text".into());
        assert_eq!(cache.visible_for("doc-1"), Some("v1 text"));
        assert_eq!(cache.visible_for("doc-2"), None);
    }

    #[test]
    fn artifact_bridge_validates_origins_and_parses_all_protocol_messages() {
        assert!(is_allowed_artifact_origin("null", "https://pi.local"));
        assert!(is_allowed_artifact_origin(
            "https://pi.local",
            "https://pi.local"
        ));
        assert!(!is_allowed_artifact_origin(
            "https://evil.example",
            "https://pi.local"
        ));
        assert!(!is_allowed_artifact_origin("", "https://pi.local"));

        assert_eq!(
            parse_artifact_bridge_message(&json!({"channel": "p2-view", "type": "hello"})),
            Some(ArtifactBridgeMessage::Hello)
        );
        assert_eq!(
            parse_artifact_bridge_message(&json!({
                "channel": "p2.artifact",
                "type": "state",
                "state": {"count": 3}
            })),
            Some(ArtifactBridgeMessage::SetState {
                state: json!({"count": 3})
            })
        );
        assert_eq!(
            parse_artifact_bridge_message(&json!({
                "channel": "p2-artifact-diagnostic",
                "level": "error",
                "message": "ReferenceError: x"
            })),
            Some(ArtifactBridgeMessage::Error {
                level: "error".into(),
                message: "ReferenceError: x".into()
            })
        );
        assert_eq!(
            parse_artifact_bridge_message(&json!({
                "channel": "p2.artifact",
                "type": "log",
                "level": "info",
                "text": "rendered"
            })),
            Some(ArtifactBridgeMessage::Log {
                level: "info".into(),
                text: "rendered".into()
            })
        );
        assert_eq!(
            parse_artifact_bridge_message(&json!({
                "channel": "p2-view",
                "type": "eval-result",
                "id": "req-1",
                "ok": true,
                "value": 42
            })),
            Some(ArtifactBridgeMessage::EvalResult {
                id: "req-1".into(),
                ok: true,
                value: Some(json!(42)),
                error: None
            })
        );
        assert_eq!(
            parse_artifact_bridge_message(&json!({
                "channel": "p2.artifact",
                "type": "resize",
                "height": 99999
            })),
            Some(ArtifactBridgeMessage::Resize {
                height: MAX_ARTIFACT_FRAME_HEIGHT
            })
        );
        assert_eq!(
            parse_artifact_bridge_message(&json!({
                "channel": "p2.artifact",
                "type": "open",
                "id": "chart-2",
                "kind": "html"
            })),
            Some(ArtifactBridgeMessage::Open {
                id: "chart-2".into(),
                kind: Some("html".into()),
                title: None
            })
        );
        assert_eq!(
            parse_artifact_bridge_message(&json!({"channel": "other", "type": "hello"})),
            None
        );

        let oversized = Value::String("x".repeat(MAX_ARTIFACT_STATE + 16));
        assert!(!is_within_state_limit(&oversized));
        assert!(is_within_state_limit(&json!({"ok": true})));
    }

    #[test]
    fn artifact_cache_tracks_v_minus_1_and_extracts_inline_chat_artifacts() {
        let mut cache = ArtifactTextCache::default();
        cache.update("chart", 1, "<h1>v1</h1>".into());
        cache.update("chart", 2, "<h1>v2</h1>".into());
        assert_eq!(cache.previous_for("chart", 2), Some("<h1>v1</h1>"));
        assert_eq!(cache.previous_for("chart", 1), None);

        let md_text = "Here is a chart:\n```svg\n<svg><circle r=\"4\"/></svg>\n```\n```artifact-md\n# Notes\n```\n";
        let tool_json =
            r#"{"summary":{"id":"dash","kind":"html","title":"Dashboard","version":2}}"#;
        let blocks = extract_inline_artifacts(md_text, &[("artifact_show", tool_json)]);
        assert_eq!(blocks.len(), 3);
        assert_eq!(blocks[0].id, "dash");
        assert_eq!(blocks[0].kind, "html");
        assert_eq!(blocks[0].version, 2);
        assert_eq!(blocks[1].kind, "svg");
        assert!(
            blocks[1]
                .content
                .as_deref()
                .unwrap_or("")
                .contains("<circle")
        );
        assert_eq!(blocks[2].kind, "md");
    }
}

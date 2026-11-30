//! Worker facet for the `search` plugin (`p2.search-indexer` and `p2.search-index-scan`).
//!
//! Feeds top-level conversations (the main conversation and its `/tree` branches) and subagents'
//! committed messages into the server's `p2.search-feed` index with per-conversation acknowledged
//! catch-up, and serves `p2.search-index-scan` (`scanned`) for server-driven index rebuilds.

use std::{
    collections::HashSet,
    sync::{
        Arc, LazyLock,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use indexmap::IndexMap;
use pi_rs_chord::{
    Error, Result,
    context::Context,
    contracts::{Contract, Member},
    data::ChordError,
    host::{Facet, FacetHost, Held, Host, Members, ObjectSelf, ServeOptions, define_facet},
    json::JsonValue,
    remote::{RemotePeer, RemoteReference},
    watch::WatchCall,
};
use pi_rs_durable::{
    ASSISTANT_ENTRY, CommitChange, ConversationId, ConversationRecord, Cursor,
    DocumentCommitChange, EntryId, EntryQuery, EntryRecord, ROOT_CONVERSATION_ID,
    documents::resolve_address, harness::Conversation, session::ObservedCommit,
};
use regex::Regex;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::Notify;

use crate::{
    api::v1::{p2_contracts::lookup, server::service_of, worker::worker_of},
    plugins::subagents::contract_worker::{SubagentState, subagents_doc},
    runtime::{main_conversation::top_level_conversations, principals::Principal},
};

use super::db::IndexedMessage;

const PAGE: usize = 200;
const SHELL_ENTRY: &str = "p2.shell";
const PEER_MESSAGE_ENTRY: &str = "p2.peer-message";
const AGENT_MESSAGE_ENTRY: &str = "p2.agent-message";
const OPEN_POLL_DELAY: Duration = Duration::from_millis(25);
const RETRY_DELAY: Duration = Duration::from_secs(1);

static ATTACHMENT_REF_RE: LazyLock<Regex> = LazyLock::new(|| {
    // INFALLIBLE: compile-time constant regex matching attachment references.
    Regex::new(r"(!?)\[((?:\\.|[^\\\]\n])*)\]\(attachment:([A-Za-z0-9_-]+)\)")
        .expect("compiled attachment reference regex")
});

fn indexer_contract() -> Result<Arc<Contract>> {
    let members = IndexMap::from([(
        "scanned".into(),
        Member::State(JsonValue::from_serde(json!({"type": "boolean"}))),
    )]);
    Ok(Arc::new(Contract::local(
        "p2.search-indexer",
        1,
        Vec::new(),
        members,
    )?))
}

fn index_scan_contract() -> Result<Arc<Contract>> {
    Ok(Arc::new(lookup("p2.search-index-scan")?))
}

fn feed_contract() -> Result<Arc<Contract>> {
    Ok(Arc::new(lookup("p2.search-feed")?))
}

/// Replaces `attachment:` Markdown references with bracketed labels (`[name]`), matching
/// upstream `plainReferences`.
pub(crate) fn plain_references(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last = 0usize;
    for captures in ATTACHMENT_REF_RE.captures_iter(text) {
        let Some(whole) = captures.get(0) else {
            continue;
        };
        out.push_str(&text[last..whole.start()]);
        let raw_label = captures.get(2).map_or("", |m| m.as_str());
        let label = unescape_label(raw_label);
        out.push('[');
        out.push_str(&label);
        out.push(']');
        last = whole.end();
    }
    out.push_str(&text[last..]);
    out
}

fn unescape_label(label: &str) -> String {
    let mut out = String::with_capacity(label.len());
    let mut chars = label.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\'
            && let Some(escaped) = chars.next()
        {
            out.push(escaped);
            continue;
        }
        out.push(ch);
    }
    out
}

fn person_message_text(data: Option<&Value>) -> Option<&str> {
    let obj = data?.as_object()?;
    let author = obj.get("author")?.as_object()?;
    let kind = author.get("kind")?.as_str()?;
    if !matches!(kind, "owner" | "guest") {
        return None;
    }
    author.get("name")?.as_str()?;
    obj.get("text")?.as_str()
}

fn peer_message_text<'a>(kind: &str, data: Option<&'a Value>) -> Option<&'a str> {
    if kind != PEER_MESSAGE_ENTRY {
        return None;
    }
    data?.as_object()?.get("text")?.as_str()
}

fn agent_message_text<'a>(kind: &str, data: Option<&'a Value>) -> Option<&'a str> {
    if kind != AGENT_MESSAGE_ENTRY {
        return None;
    }
    let obj = data?.as_object()?;
    let intent = obj.get("intent")?.as_str()?;
    if !matches!(intent, "answered" | "failed" | "question" | "note") {
        return None;
    }
    obj.get("text")?.as_str()
}

fn extract_content_text(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(parts)) => parts
            .iter()
            .filter_map(|part| {
                (part.get("type").and_then(Value::as_str) == Some("text"))
                    .then(|| part.get("text").and_then(Value::as_str))
                    .flatten()
            })
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// Extracts the indexable user or assistant message from a committed Durable entry, matching
/// upstream `indexedMessage` in `apps/p2/plugins/search/worker.ts`.
pub(crate) fn indexed_message(entry: &EntryRecord) -> Option<IndexedMessage> {
    let model = entry.model.as_deref()?;
    let role = model.first()?.get("role")?.as_str()?;
    if role != "user" && role != "assistant" {
        return None;
    }
    // Durable's own entries with user messages (compaction summaries, handoffs) are not inputs;
    // neither are user shell commands (`!cmd`), whose model message is the command's output.
    if role == "user" && entry.kind.starts_with("pi.") && entry.kind != "pi.user" {
        return None;
    }
    if entry.kind == SHELL_ENTRY {
        return None;
    }
    if role == "assistant" && entry.kind != ASSISTANT_ENTRY.kind() {
        return None;
    }

    let messages: Vec<&Value> = model
        .iter()
        .filter(|message| message.get("role").and_then(Value::as_str) == Some(role))
        .collect();

    let typed = if role == "user" {
        if let Some(person_text) = person_message_text(entry.data.as_ref()) {
            Some(plain_references(person_text))
        } else {
            peer_message_text(&entry.kind, entry.data.as_ref())
                .or_else(|| agent_message_text(&entry.kind, entry.data.as_ref()))
                .map(str::to_owned)
        }
    } else {
        None
    };

    let text = typed.unwrap_or_else(|| {
        messages
            .iter()
            .map(|message| extract_content_text(message.get("content")))
            .collect::<Vec<_>>()
            .join("\n")
    });

    if text.trim().is_empty() {
        return None;
    }

    let timestamp = messages
        .first()
        .and_then(|message| message.get("timestamp"))
        .and_then(Value::as_i64)
        .unwrap_or(0);

    Some(IndexedMessage {
        conversation_id: entry.conversation_id as i64,
        entry_id: entry.id as i64,
        role: role.to_owned(),
        timestamp,
        text,
    })
}

enum FeedRef {
    Remote(RemoteReference),
    Local(Held),
}

impl FeedRef {
    async fn wait(&self, ctx: &Context) -> Result<()> {
        match self {
            Self::Remote(r) => r.wait(ctx).await,
            Self::Local(h) => h.wait(ctx).await,
        }
    }

    async fn call(&self, method: &str, args: JsonValue, ctx: &Context) -> Result<JsonValue> {
        match self {
            Self::Remote(r) => r.call(method, args, ctx).await,
            Self::Local(h) => h.call(method, args, ctx).await,
        }
    }

    fn release(self) {
        match self {
            Self::Remote(r) => r.release(),
            Self::Local(h) => h.release(),
        }
    }
}

fn hold_feed(host: &Host, feed: &Arc<Contract>, ctx: &Context) -> Result<Option<FeedRef>> {
    if let Ok(peer) = service_of::<RemotePeer>(host, "p2.server-peer") {
        return Ok(Some(FeedRef::Remote(peer.hold(
            feed.clone(),
            JsonValue::from_serde(json!({})),
            ctx,
        )?)));
    }
    if host.served_contract(feed.name()).is_some() {
        return Ok(Some(FeedRef::Local(host.hold(
            feed.clone(),
            JsonValue::from_serde(json!({})),
            ctx,
        )?)));
    }
    Ok(None)
}

async fn feed_cursor(feed: &FeedRef, conversation: ConversationId, ctx: &Context) -> Result<u64> {
    let value = feed
        .call(
            "cursor",
            JsonValue::from_serde(json!({ "conversation": conversation })),
            ctx,
        )
        .await?
        .to_serde()?;
    Ok(value.as_u64().unwrap_or(0))
}

async fn feed_index(
    feed: &FeedRef,
    conversation: ConversationId,
    messages: &[IndexedMessage],
    through: EntryId,
    ctx: &Context,
) -> Result<()> {
    let payload = json!({
        "conversation": conversation,
        "messages": messages,
        "through": through,
    });
    let _ = feed
        .call("index", JsonValue::from_serde(payload), ctx)
        .await?;
    Ok(())
}

/// Sends a conversation's entries after `through` up to the newest, a page at a time; each call
/// returns once the server committed it. The cursor sent with a page stays `through` until the
/// last page, so an interruption makes the next scan start over the same range.
async fn catch_up(
    conversation: &Conversation,
    feed: &FeedRef,
    through: EntryId,
    ctx: &Context,
) -> Result<EntryId> {
    let newest = conversation
        .entries(EntryQuery::default(), 1, None, ctx)
        .await
        .map_err(|e| Error::Invalid(e.to_string()))?;
    let Some(upper) = newest.items.first().map(|entry| entry.id) else {
        return Ok(through);
    };
    if upper <= through {
        return Ok(through);
    }

    let mut cursor: Option<Cursor> = None;
    loop {
        let page = conversation
            .entries(
                EntryQuery {
                    conversation_id: conversation.id,
                    min_entry_id: Some(through.saturating_add(1)),
                    max_entry_id: Some(upper),
                    order: None,
                },
                PAGE,
                cursor.as_ref(),
                ctx,
            )
            .await
            .map_err(|e| Error::Invalid(e.to_string()))?;
        cursor = page.next;
        let messages: Vec<IndexedMessage> = page.items.iter().filter_map(indexed_message).collect();
        let next_through = if cursor.is_none() { upper } else { through };
        feed_index(feed, conversation.id, &messages, next_through, ctx).await?;
        if cursor.is_none() {
            break;
        }
    }
    Ok(upper)
}

fn commit_triggers_scan(commit: &ObservedCommit) -> bool {
    let changes = match commit {
        ObservedCommit::Stored(stored) => &stored.changes,
        ObservedCommit::Memory(changes) => changes,
    };
    changes.iter().any(|change| match change {
        CommitChange::Entry { .. } => true,
        CommitChange::Document(DocumentCommitChange::Change { record, .. }) => {
            record.kind == "p2.subagents"
        }
        _ => false,
    })
}

fn is_unavailable_error(error: &Error) -> bool {
    matches!(error, Error::Chord(chord) if chord.code == "unavailable")
}

fn indexer_members(object: &mut ObjectSelf) -> Result<Members> {
    let host = object.host();
    let feed = feed_contract()?;
    let scanned = object.writable(JsonValue::from_serde(json!(false)))?;
    let scanned_writer = scanned.clone();

    object.on_live(move |ctx| {
        let host = host.clone();
        let feed = feed.clone();
        let scanned_writer = scanned_writer.clone();
        Box::pin(async move {
            let Ok(worker) = worker_of(&host) else {
                return Ok(());
            };
            // Wait until the worker harness is open before following commits.
            let parts = loop {
                if worker.stopping() || ctx.context.is_aborted() {
                    return Ok(());
                }
                if let Ok(parts) = worker.harness() {
                    break parts;
                }
                if ctx
                    .context
                    .await_with(tokio::time::sleep(OPEN_POLL_DELAY))
                    .await
                    .is_err()
                {
                    return Ok(());
                }
            };

            let durable = parts.durable.clone();
            let commit_version = Arc::new(AtomicU64::new(0));
            let notify = Arc::new(Notify::new());
            let version_sub = commit_version.clone();
            let notify_sub = notify.clone();
            let _sub = durable
                .session
                .follow_commits(move |commit, _| {
                    if commit_triggers_scan(commit) {
                        version_sub.fetch_add(1, Ordering::AcqRel);
                        notify_sub.notify_one();
                    }
                    Ok(())
                })
                .map_err(|e| Error::Invalid(e.to_string()))?;

            let subagents = subagents_doc();
            let subagents_addr = resolve_address(&subagents, Some(ROOT_CONVERSATION_ID), None)
                .map_err(|e| Error::Invalid(e.to_string()))?;

            let Some(feed_ref) = hold_feed(&host, &feed, &ctx.context)? else {
                // No server feed available (e.g. isolated worker without search server).
                let _ = scanned_writer.set(JsonValue::from_serde(json!(true)), &ctx.context);
                return Ok(());
            };

            let run = async {
                while !worker.stopping() && !ctx.context.is_aborted() {
                    let seen = commit_version.load(Ordering::Acquire);
                    let pass: Result<()> = async {
                        feed_ref.wait(&ctx.context).await?;
                        let mut ids = top_level_conversations(&durable.session, &ctx.context)
                            .await
                            .map_err(|e| Error::Invalid(e.to_string()))?;
                        if let Some(snapshot) = durable
                            .session
                            .snapshot(&subagents, &subagents_addr, &ctx.context)
                            .await
                            .map_err(|e| Error::Invalid(e.to_string()))?
                            && let Ok(state) = serde_json::from_value::<SubagentState>(
                                Value::Object((*snapshot).clone()),
                            )
                        {
                            for agent in state.agents.values() {
                                ids.push(agent.conversation_id);
                            }
                        }
                        let mut unique = HashSet::new();
                        ids.retain(|id| unique.insert(*id));

                        let ids_tx = ids;
                        let records: Vec<Arc<ConversationRecord>> = durable
                            .session
                            .commit(
                                async move |tx| {
                                    let mut found = Vec::with_capacity(ids_tx.len());
                                    for id in ids_tx {
                                        if let Some(record) = tx.conversation(id).await? {
                                            found.push(record);
                                        }
                                    }
                                    Ok(found)
                                },
                                &ctx.context,
                            )
                            .await
                            .map_err(|e| Error::Invalid(e.to_string()))?;

                        for record in records {
                            let Some(conversation) = durable
                                .conversation(record.id, &ctx.context)
                                .await
                                .map_err(|e| Error::Invalid(e.to_string()))?
                            else {
                                continue;
                            };
                            let through = feed_cursor(&feed_ref, record.id, &ctx.context).await?;
                            let fork_at = record.parent.as_ref().map_or(0, |p| p.at);
                            catch_up(&conversation, &feed_ref, through.max(fork_at), &ctx.context)
                                .await?;
                        }
                        scanned_writer.set(JsonValue::from_serde(json!(true)), &ctx.context)?;
                        Ok(())
                    }
                    .await;

                    if let Err(error) = pass {
                        if worker.stopping() || ctx.context.is_aborted() {
                            return Ok(());
                        }
                        if !is_unavailable_error(&error) {
                            eprintln!("p2 search: indexing failed, retrying: {error}");
                        }
                        if ctx
                            .context
                            .await_with(tokio::time::sleep(RETRY_DELAY))
                            .await
                            .is_err()
                        {
                            return Ok(());
                        }
                        continue;
                    }

                    if commit_version.load(Ordering::Acquire) != seen {
                        continue;
                    }
                    let notified = notify.notified();
                    if commit_version.load(Ordering::Acquire) != seen {
                        continue;
                    }
                    if ctx.context.await_with(notified).await.is_err() {
                        return Ok(());
                    }
                }
                Ok(())
            }
            .await;

            feed_ref.release();
            run
        })
    });

    let mut members = Members::new();
    members.state("scanned", scanned)?;
    Ok(members)
}

fn index_scan_members(
    object: &mut ObjectSelf,
    principal: Option<&Value>,
    indexer_c: &Arc<Contract>,
) -> Result<Members> {
    let parsed = principal
        .map(Principal::deserialize)
        .transpose()
        .map_err(|e| Error::Invalid(e.to_string()))?;
    if parsed != Some(Principal::Server) {
        return Err(ChordError::new("forbidden", "server only").into());
    }
    let indexer = object.get(indexer_c.clone(), JsonValue::from_serde(json!({})))?;
    let mut members = Members::new();
    members.method("scanned", move |_args, ctx| {
        let indexer = indexer.clone();
        Box::pin(async move {
            indexer.wait(&ctx.context).await?;
            let source = indexer.member("scanned")?;
            let is_done = || -> Result<bool> {
                Ok(source.value()?.to_json().to_serde()?.as_bool() == Some(true))
            };
            if is_done()? {
                return Ok(JsonValue::Null);
            }
            let notify = Arc::new(Notify::new());
            let notify_sub = notify.clone();
            let notify_end = notify.clone();
            let _sub = source.subscribe(
                move |call, _| {
                    if let WatchCall::Value { value, .. } = call
                        && value.to_serde().ok().and_then(|v| v.as_bool()) == Some(true)
                    {
                        notify_sub.notify_one();
                    }
                    Ok(())
                },
                move |_| notify_end.notify_one(),
            );
            loop {
                if is_done()? {
                    return Ok(JsonValue::Null);
                }
                ctx.context
                    .await_with(notify.notified())
                    .await
                    .map_err(|e| ChordError::new("aborted", e.to_string()))?;
            }
        })
    })?;
    Ok(members)
}

/// The search plugin's worker facet: `p2.search-indexer` and `p2.search-index-scan`.
pub fn worker_facet() -> Result<Facet> {
    let indexer = indexer_contract()?;
    let scan = index_scan_contract()?;
    Ok(define_facet(move |host: &mut FacetHost| {
        host.serve(
            indexer.clone(),
            |_params, _principal, object| indexer_members(object),
            ServeOptions::default(),
        )?;
        let indexer_for_scan = indexer.clone();
        host.serve(
            scan.clone(),
            move |_params, principal, object| {
                index_scan_members(object, principal, &indexer_for_scan)
            },
            ServeOptions::default(),
        )?;
        Ok(())
    }))
}

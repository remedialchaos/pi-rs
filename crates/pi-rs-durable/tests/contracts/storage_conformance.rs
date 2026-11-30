use pi_rs_durable::{
    storage::{
        CommitResult, DocumentPoint, Storage, StorageResult, StorageWrite, jsonl::JsonlStorage,
        memory::MemoryStorage, sqlite::SqliteStorage, store::StoreStorage,
    },
    testing::storage_conformance::run_storage_conformance,
};
use serde_json::{Value, json};

#[test]
fn memory_conforms() -> StorageResult<()> {
    run_storage_conformance(|| Ok(MemoryStorage::new()))
}

#[test]
fn sqlite_conforms() -> StorageResult<()> {
    run_storage_conformance(SqliteStorage::in_memory)
}

#[test]
fn chord_store_conforms() -> StorageResult<()> {
    run_storage_conformance(StoreStorage::in_memory)
}

#[test]
fn jsonl_conforms() -> StorageResult<()> {
    let root = tempfile::tempdir()?;
    let mut case = 0;
    run_storage_conformance(|| {
        case += 1;
        JsonlStorage::open(root.path().join(format!("case-{case}.jsonl")))
    })
}

fn write(value: Value) -> StorageResult<StorageWrite> {
    Ok(serde_json::from_value(value)?)
}

#[test]
fn chord_store_persists_native_tables_revisions_and_rolls_back_backend_errors() -> StorageResult<()>
{
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("chord.sqlite");
    let s = StoreStorage::open_named(&path, "app/testing")?;
    let sql = rusqlite::Connection::open(&path)?;
    sql.execute("UPDATE chord_meta SET outbox=1 WHERE singleton=1", [])?;
    let mut published = Vec::new();
    let batch = [vec![
        write(json!({"type":"conversation","value":{"id":1}}))?,
        write(
            json!({"type":"entry","value":{"id":2,"conversationId":1,"kind":"marker","head":2}}),
        )?,
        write(
            json!({"type":"document.create","record":{"id":3,"kind":"notes","scope":{"kind":"conversation","conversationId":1},"history":"rewindable","fork":"asOf"},"content":{"kind":"base","version":1,"value":{"n":1}}}),
        )?,
    ]];
    assert!(matches!(
        s.commit(&batch, &mut |_, seq| published.push(seq))?,
        CommitResult::Stored { stored: 1 }
    ));
    assert_eq!(published.len(), 1);
    let seq = published[0];
    let sql_seq = i64::try_from(seq)
        .map_err(|error| pi_rs_durable::storage::StorageError::Backend(error.to_string()))?;
    let row = sql.query_row(
        "SELECT commit_seq, \"record$v\" FROM \"app/testing:entries\" WHERE id=2",
        [],
        |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
    )?;
    assert_eq!(row, (sql_seq, 1));
    let owner = sql.query_row(
        "SELECT owner,namespace,history FROM chord_documents WHERE id=3",
        [],
        |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        },
    )?;
    assert_eq!(
        (owner.0.as_str(), owner.1.as_str(), owner.2.as_str()),
        ("app/testing", "conversation:1", "rewindable")
    );
    let revision = sql.query_row(
        "SELECT seq,kind,content FROM chord_revisions WHERE document_id=3",
        [],
        |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        },
    )?;
    assert_eq!(
        (revision.0, revision.1.as_str(), revision.2.as_str()),
        (sql_seq, "base", "{\"n\":1}")
    );
    let outbox: String = sql.query_row(
        "SELECT writes FROM chord_outbox WHERE seq=?",
        [sql_seq],
        |r| r.get(0),
    )?;
    let outbox: Vec<Value> = serde_json::from_str(&outbox)?;
    assert!(outbox.iter().any(|w| w["kind"] == "document.create"));
    assert!(
        outbox
            .iter()
            .any(|w| w["table"] == "app/testing:entry_heads")
    );

    sql.execute_batch("CREATE TRIGGER failed_entry BEFORE INSERT ON \"app/testing:entries\" WHEN NEW.id=9 BEGIN SELECT RAISE(ABORT,'injected write failure'); END;")?;
    let batches = [
        vec![write(
            json!({"type":"document.change","id":3,"content":{"kind":"delta","version":1,"ops":[["s",["n"],2]]}}),
        )?],
        vec![write(
            json!({"type":"entry","value":{"id":9,"conversationId":1,"kind":"note"}}),
        )?],
    ];
    let error = s.commit(&batches, &mut |_, seq| published.push(seq));
    assert!(error.is_err_and(|error| error.to_string().contains("injected write failure")));
    assert_eq!(published, [seq]);
    assert!(s.entry(9)?.is_none());
    assert_eq!(
        s.document(3, DocumentPoint::Current)?
            .map(|d| Value::Object(d.value)),
        Some(json!({"n":1}))
    );
    assert_eq!(
        sql.query_row(
            "SELECT last_seq FROM chord_meta WHERE singleton=1",
            [],
            |r| r.get::<_, i64>(0)
        )?,
        sql_seq
    );
    assert_eq!(
        sql.query_row("SELECT count(*) FROM chord_outbox", [], |r| r
            .get::<_, i64>(0))?,
        1
    );
    s.close()?;
    let reopened = StoreStorage::open_named(&path, "app/testing")?;
    assert_eq!(reopened.mint_id()?, 4);
    assert_eq!(reopened.entry(2)?.map(|e| e.commit_seq), Some(seq));
    assert_eq!(
        reopened
            .document(3, DocumentPoint::Seq(seq))?
            .map(|d| Value::Object(d.value)),
        Some(json!({"n":1}))
    );
    Ok(())
}

#[tokio::test]
async fn chord_store_claims_and_allocator_are_shared_but_records_are_scoped()
-> Result<(), Box<dyn std::error::Error>> {
    use pi_rs_chord::{
        sqlite::{Options, SqliteDatabase},
        store::StoreEngine,
    };
    let db = SqliteDatabase::open(":memory:", Options::default()).await?;
    let store = StoreEngine::open(db).await?;
    let first = StoreStorage::from_store(store.clone(), "first")?;
    let duplicate = StoreStorage::from_store(store.clone(), "first");
    assert!(duplicate.is_err_and(|error| error.to_string().contains("claimed")));
    let second = StoreStorage::from_store(store.clone(), "second")?;
    assert_eq!(first.mint_id()?, 2);
    assert_eq!(second.mint_id()?, 3);
    let batches = [vec![
        write(json!({"type":"conversation","value":{"id":1}}))?,
        write(
            json!({"type":"document.create","record":{"id":2,"kind":"notes","scope":{"kind":"session"}},"content":{"kind":"base","version":1,"value":{}}}),
        )?,
    ]];
    first.commit(&batches, &mut |_, _| {})?;
    assert!(first.document(2, DocumentPoint::Current)?.is_some());
    assert!(second.document(2, DocumentPoint::Current)?.is_none());
    assert!(second.conversation(1)?.is_none());
    first.close()?;
    assert!(store.claims().held());
    let reopened = StoreStorage::from_store(store.clone(), "first")?;
    assert!(reopened.conversation(1)?.is_some());
    assert_eq!(reopened.mint_id()?, 4);
    reopened.close()?;
    second.close()?;
    assert!(!store.claims().held());
    assert!(store.meta().await?.last_seq > 0);
    Ok(())
}

#[tokio::test]
async fn chord_store_commit_publishes_to_live_query_and_changes_watcher()
-> Result<(), Box<dyn std::error::Error>> {
    use indexmap::IndexMap;
    use pi_rs_chord::{
        context::Context,
        contracts::schema,
        sqlite::{Options, SqliteDatabase},
        store::{
            Bindings, ColumnRecord, ColumnType, JsonColumn, LiveShape, Projection, Query, ReadPlan,
            ReadRange, StoreEngine, TableDefinition,
        },
    };
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    let db = SqliteDatabase::open(":memory:", Options::default()).await?;
    let store = StoreEngine::open(db).await?;
    let storage = StoreStorage::from_store(store.clone(), "durable")?;

    let record_col = JsonColumn::new(schema::unknown(), 1, None)?.record();
    let conversations_def = TableDefinition::new(
        "conversations",
        1,
        IndexMap::from([
            ("id".into(), ColumnRecord::new(ColumnType::Int)),
            (
                "owner_conversation_id".into(),
                ColumnRecord::new(ColumnType::Int),
            ),
            ("owner_task_id".into(), ColumnRecord::new(ColumnType::Int)),
            ("record".into(), record_col),
        ]),
        vec!["id".into()],
        IndexMap::from([
            (
                "by_owner_conversation".into(),
                vec!["owner_conversation_id".into()],
            ),
            ("by_owner_task".into(), vec!["owner_task_id".into()]),
        ]),
    )?;
    let plan = ReadPlan::new(
        Query::new("durable", conversations_def)?,
        None,
        Projection::default(),
        false,
        Bindings::default(),
    )?;
    let live = store.live_query(LiveShape::Rows {
        range: ReadRange {
            limit: 10,
            ..Default::default()
        },
        paged: false,
    })?;
    live.read(&store, plan, Context::background()).await?;
    assert_eq!(live.value()?.to_json().to_serde()?, json!([]));

    let notifications = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&notifications);
    let _sub = live.source().subscribe(
        move |_, _| {
            counter.fetch_add(1, Ordering::SeqCst);
            Ok(())
        },
        |_| {},
    );
    let mut changes = store.changes();

    let mut seqs = Vec::new();
    let result = storage.commit(
        &[vec![write(
            json!({"type":"conversation","value":{"id":1}}),
        )?]],
        &mut |_, seq| seqs.push(seq),
    )?;
    assert!(matches!(result, CommitResult::Stored { stored: 1 }));
    assert_eq!(seqs.len(), 1);
    assert_eq!(notifications.load(Ordering::SeqCst), 1);
    assert_eq!(*changes.borrow_and_update(), seqs[0] as i64);
    let rows = live.value()?.to_json().to_serde()?;
    assert_eq!(rows.as_array().map(Vec::len), Some(1));
    assert_eq!(rows[0]["id"], json!(1));

    // A refused commit must not trigger a spurious live-query notification.
    let refused = storage.commit(
        &[vec![write(
            json!({"type":"conversation","value":{"id":1}}),
        )?]],
        &mut |_, _| {},
    )?;
    assert!(matches!(refused, CommitResult::Refused { stored: 0, .. }));
    assert_eq!(notifications.load(Ordering::SeqCst), 1);

    storage.close()?;
    Ok(())
}

#[tokio::test]
async fn chord_store_scans_including_ascending_entries_do_not_reprepare_across_limits()
-> Result<(), Box<dyn std::error::Error>> {
    use pi_rs_chord::{
        sqlite::{BOUND_LIMIT, Options, SqliteDatabase},
        store::StoreEngine,
    };
    use pi_rs_durable::storage_types::*;
    use rusqlite::StatementStatus;

    let db = SqliteDatabase::open(":memory:", Options::default()).await?;
    let store = StoreEngine::open(db).await?;
    let storage = StoreStorage::from_store(store.clone(), "harness")?;

    let writes = vec![
        write(json!({"type":"conversation","value":{"id":1}}))?,
        write(json!({"type":"entry","value":{"id":2,"conversationId":1,"kind":"note","head":2}}))?,
        write(json!({
            "type":"task",
            "value":{
                "id":3,"conversationId":1,"kind":"work","version":1,
                "input":null,"background":false,"abortRequested":false,
                "state":{"status":"pending","checkpoint":null}
            }
        }))?,
        write(json!({
            "type":"submission",
            "value":{
                "id":4,"conversationId":1,"requestId":"req-1",
                "status":"queued","type":"input"
            }
        }))?,
        write(json!({
            "type":"document.create",
            "record":{"id":5,"kind":"doc","scope":{"kind":"session"}},
            "content":{"kind":"base","version":1,"value":{}}
        }))?,
    ];
    storage.commit(&[writes], &mut |_, _| {})?;

    let run_all = |limit: usize| -> StorageResult<()> {
        assert_eq!(
            storage
                .scan_conversations(&ConversationQuery::default(), limit, None)?
                .items
                .len(),
            1
        );
        assert_eq!(
            storage
                .scan_entries(
                    &EntryQuery {
                        conversation_id: 1,
                        ..Default::default()
                    },
                    limit,
                    None,
                )?
                .items
                .len(),
            1
        );
        assert_eq!(
            storage
                .scan_entries(
                    &EntryQuery {
                        conversation_id: 1,
                        order: Some(ScanOrder::Ascending),
                        ..Default::default()
                    },
                    limit,
                    None,
                )?
                .items
                .len(),
            1
        );
        assert_eq!(
            storage
                .scan_tasks(
                    &TaskQuery {
                        status: Some(TaskStatus::Pending),
                        ..Default::default()
                    },
                    limit,
                    None,
                )?
                .items
                .len(),
            1
        );
        assert_eq!(
            storage
                .scan_submissions(&SubmissionQuery::default(), limit, None)?
                .items
                .len(),
            1
        );
        assert_eq!(
            storage
                .scan_documents(
                    &DocumentQuery {
                        scope: DocumentScope::Session,
                        kind: None,
                        at: DocumentPoint::Current,
                    },
                    limit,
                    None,
                )?
                .items
                .len(),
            1
        );
        assert!(storage.find_latest_head_marker(1, None)?.is_some());
        Ok(())
    };

    let statements = vec![
        format!(
            "SELECT record, \"record$v\" FROM \"harness:conversations\" ORDER BY id ASC {BOUND_LIMIT}"
        ),
        format!(
            "SELECT record, \"record$v\" FROM \"harness:entries\" WHERE conversation_id=? ORDER BY id DESC {BOUND_LIMIT}"
        ),
        format!(
            "SELECT record, \"record$v\" FROM \"harness:entries\" WHERE conversation_id=? ORDER BY id ASC {BOUND_LIMIT}"
        ),
        format!(
            "SELECT record, \"record$v\" FROM \"harness:tasks\" WHERE status=? ORDER BY id ASC {BOUND_LIMIT}"
        ),
        format!(
            "SELECT record, \"record$v\" FROM \"harness:submissions\" ORDER BY id ASC {BOUND_LIMIT}"
        ),
        format!(
            "SELECT meta,retired_at FROM chord_documents WHERE owner=? AND namespace=? AND id>? AND meta IS NOT NULL AND retired_at IS NULL ORDER BY id ASC {BOUND_LIMIT}"
        ),
        format!(
            "SELECT id FROM \"harness:entry_heads\" WHERE conversation_id=? ORDER BY id DESC {BOUND_LIMIT}"
        ),
    ];

    run_all(1)?;
    let reset = statements.clone();
    store
        .database()
        .call(move |c| {
            for sql in &reset {
                let stmt = c.prepare_cached(sql)?;
                let _ = stmt.reset_status(StatementStatus::Run);
                let _ = stmt.reset_status(StatementStatus::RePrepare);
            }
            Ok(())
        })
        .await?;

    run_all(5)?;
    let check = statements;
    let counts = store
        .database()
        .call(move |c| {
            let mut out = Vec::with_capacity(check.len());
            for sql in &check {
                let stmt = c.prepare_cached(sql)?;
                out.push((
                    sql.clone(),
                    stmt.get_status(StatementStatus::Run),
                    stmt.get_status(StatementStatus::RePrepare),
                ));
            }
            Ok(out)
        })
        .await?;
    for (sql, runs, reprepares) in counts {
        assert!(runs > 0, "expected cached statement to run: {sql}");
        assert_eq!(reprepares, 0, "unexpected reprepare for statement: {sql}");
    }

    storage.close()?;
    Ok(())
}

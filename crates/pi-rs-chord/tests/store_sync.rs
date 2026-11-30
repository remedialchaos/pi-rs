use pi_rs_chord::{
    Result,
    sqlite::{Options, SqliteDatabase, apply_migrations_in},
    store::{self, OutboxCommit},
    sync::{self, BatchReader, FileSystemSyncRemote, PutBatchResult},
};
use serde_json::json;
use std::io::{Read, Write};
#[tokio::test]
async fn v1_store_upgrades_on_disk_and_live_uniqueness_outbox_floor_remain_enforced() -> Result<()>
{
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("store.db");
    let db = SqliteDatabase::open(&file, Options::default()).await?;
    db.transaction(|db|{apply_migrations_in(db,"chord_store_schema",&store::migrations()[..1])?;db.execute_batch("INSERT INTO chord_documents VALUES (2,'o','ns','k','','rewindable',1,NULL,NULL,1,1,'0123456789abcdef'); INSERT INTO chord_revisions VALUES(2,1,'base',1,'{\"s\":\"old\"}');")?;Ok(())}).await?;
    let meta = store::apply_store_schema(&db).await?;
    assert_eq!(meta.next_id, 2);
    db.transaction(|db|{assert!(db.execute_batch("INSERT INTO chord_documents(id,owner,namespace,kind,key,history,created_at,revision,version,fingerprint) VALUES(3,'o','ns','k','','latest',2,1,1,'f')").is_err());db.execute_batch("UPDATE chord_documents SET host='h',retired_at=2 WHERE id=2; INSERT INTO chord_documents(id,owner,namespace,kind,key,history,created_at,revision,version,fingerprint) VALUES(3,'o','ns','k','','latest',2,1,1,'f'); UPDATE chord_meta SET last_seq=2,outbox=1,next_id=4;INSERT INTO chord_outbox VALUES(1,1,3,'[]'),(2,1,4,'[]');")?;Ok(())}).await?;
    assert_eq!(store::read_outbox(&db, 0, 100).await?.len(), 2);
    store::trim_outbox(&db, 1).await?;
    assert!(store::read_outbox(&db, 0, 100).await.is_err());
    assert_eq!(store::read_outbox(&db, 1, 100).await?[0].next_id, 4);
    assert!(store::trim_outbox(&db, 3).await.is_err());
    db.close().await?;
    let raw = rusqlite::Connection::open(&file)?;
    assert_eq!(
        raw.query_row("SELECT version FROM chord_store_schema", [], |r| r
            .get::<_, u32>(0))?,
        3
    );
    assert_eq!(
        raw.query_row("SELECT host FROM chord_documents WHERE id=2", [], |r| {
            r.get::<_, String>(0)
        })?,
        "h"
    );
    assert_eq!(
        raw.query_row(
            "SELECT count(*) FROM pragma_table_list WHERE name LIKE 'chord_%' AND strict=1",
            [],
            |r| r.get::<_, i64>(0)
        )?,
        6
    );
    Ok(())
}
fn gzip(bytes: &[u8]) -> Result<Vec<u8>> {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(bytes)?;
    Ok(encoder.finish()?)
}
#[test]
fn gzip_jsonl_rejects_old_version_nonincreasing_sequences_truncation_and_bad_utf8() -> Result<()> {
    let commits = vec![
        OutboxCommit {
            seq: 1,
            next_id: 3,
            writes: vec![json!({"kind":"document.retire","id":2,"revision":2})],
        },
        OutboxCommit {
            seq: 4,
            next_id: 4,
            writes: vec![],
        },
    ];
    let bytes = sync::encode_batch(Vec::new(), commits.clone())?;
    assert_eq!(
        BatchReader::new(bytes.as_slice()).collect::<Result<Vec<_>>>()?,
        commits
    );
    assert_eq!(
        sync::encode_log_line(&commits[1])?,
        "{\"v\":2,\"seq\":4,\"nextId\":4,\"writes\":[]}\n"
    );
    for body in [
        b"{\"v\":1,\"seq\":1,\"nextId\":3,\"writes\":[]}\n".as_slice(),
        b"{\"v\":2,\"seq\":0,\"nextId\":3,\"writes\":[]}\n",
        b"{}",
        b"\xff\n",
    ] {
        assert!(
            BatchReader::new(gzip(body)?.as_slice())
                .collect::<Result<Vec<_>>>()
                .is_err()
        );
    }
    let duplicate = format!(
        "{}{}",
        sync::encode_log_line(&commits[0])?,
        sync::encode_log_line(&commits[0])?
    );
    assert!(
        BatchReader::new(gzip(duplicate.as_bytes())?.as_slice())
            .collect::<Result<Vec<_>>>()
            .is_err()
    );
    let mut truncated = bytes;
    truncated.truncate(truncated.len() - 5);
    assert!(
        BatchReader::new(truncated.as_slice())
            .collect::<Result<Vec<_>>>()
            .is_err()
    );
    Ok(())
}
#[test]
fn filesystem_remote_slots_are_single_writer_atomic_and_folded_bodies_disappear() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let remote = FileSystemSyncRemote::new(dir.path());
    for id in ["..", "../x", "/abs", "a/b", ".", ""] {
        assert!(sync::check_session_id(id).is_err());
    }
    let body = sync::encode_batch(
        Vec::new(),
        [OutboxCommit {
            seq: 1,
            next_id: 3,
            writes: vec![],
        }],
    )?;
    assert_eq!(
        remote.put_batch("session", 0, 1, "device", body.as_slice(), false)?,
        PutBatchResult::Created
    );
    assert_eq!(
        remote.put_batch("session", 0, 2, "other", &b""[..], false)?,
        PutBatchResult::Exists {
            to: 1,
            device: "device".into()
        }
    );
    assert_eq!(
        remote.put_batch("session", 2, 3, "other", &b""[..], false)?,
        PutBatchResult::NotHead { head: 1 }
    );
    assert!(
        dir.path()
            .join("session/slots/0000000000000000.json")
            .is_file()
    );
    assert_eq!(
        BatchReader::new(
            remote
                .get_batch("session", 0)?
                .ok_or_else(|| pi_rs_chord::Error::Invalid("missing batch".into()))?
        )
        .collect::<Result<Vec<_>>>()?
        .len(),
        1
    );
    remote.put_meta("session", &json!({"title":"copy"}))?;
    assert!(!dir.path().join("session/meta.json.tmp").exists());
    assert_eq!(remote.get_meta("session")?, Some(json!({"title":"copy"})));
    remote.put_snapshot("session", 1, body.as_slice())?;
    let mut bytes = Vec::new();
    if let Some(mut file) = remote.get_snapshot("session", 1)? {
        file.read_to_end(&mut bytes)?;
    }
    assert_eq!(bytes, body);
    remote.fold_batches("session", &[0])?;
    assert!(remote.get_batch("session", 0)?.is_none());
    assert_eq!(sync::remote_head(&remote.list("session")?)?, 1);
    assert_eq!(remote.sessions()?.len(), 1);
    remote.delete_snapshots("session", &[1])?;
    assert!(remote.get_snapshot("session", 1)?.is_none());
    Ok(())
}

struct SmallChunkReader {
    data: Vec<u8>,
    pos: usize,
    chunk: usize,
}
impl Read for SmallChunkReader {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        if self.pos >= self.data.len() {
            return Ok(0);
        }
        let n = out.len().min(self.chunk).min(self.data.len() - self.pos);
        out[..n].copy_from_slice(&self.data[self.pos..self.pos + n]);
        self.pos += n;
        Ok(n)
    }
}

#[tokio::test]
async fn chunked_long_lines_stream_through_batch_reader_and_archive_import() -> Result<()> {
    use indexmap::IndexMap;
    use pi_rs_chord::store::{ColumnRecord, ColumnType, Query, StoreEngine, TableDefinition};

    let big = "x".repeat(512 * 1024);
    let commits = vec![
        OutboxCommit {
            seq: 1,
            next_id: 3,
            writes: vec![json!({"kind":"document.retire","id":2,"revision":2,"note":big})],
        },
        OutboxCommit {
            seq: 2,
            next_id: 4,
            writes: vec![json!({"kind":"document.retire","id":3,"revision":3,"note":big})],
        },
    ];
    let batch = sync::encode_batch(Vec::new(), commits.clone())?;
    let decoded = BatchReader::new(SmallChunkReader {
        data: batch,
        pos: 0,
        chunk: 64,
    })
    .collect::<Result<Vec<_>>>()?;
    assert_eq!(decoded, commits);

    let table = TableDefinition::new(
        "items",
        1,
        IndexMap::from([
            ("id".into(), ColumnRecord::new(ColumnType::Str)),
            ("body".into(), ColumnRecord::new(ColumnType::Str)),
        ]),
        vec!["id".into()],
        IndexMap::new(),
    )?;
    let source_db = SqliteDatabase::open(":memory:", Options::default()).await?;
    let source = StoreEngine::open(source_db).await?;
    source.commit(table.declaration("app")?).await?;
    source
        .commit(vec![table.put("app", json!({"id": "big", "body": big}))?])
        .await?;
    let (_, body) = source.export_stream().await?;
    let archive_bytes = body.collect().await?;
    let target_db = SqliteDatabase::open(":memory:", Options::default()).await?;
    let restored = StoreEngine::import_reader(
        target_db,
        SmallChunkReader {
            data: archive_bytes,
            pos: 0,
            chunk: 64,
        },
        true,
    )
    .await?;
    assert_eq!(restored.meta().await?.last_seq, 2);
    assert_eq!(restored.count(Query::new("app", table)?).await?, 1);
    source.database().close().await?;
    restored.database().close().await
}

#[tokio::test]
async fn open_with_outbox_toggles_recording_and_drops_pending_commits_when_disabled() -> Result<()>
{
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("store.db");

    let db = SqliteDatabase::open(&path, Options::default()).await?;
    let store = pi_rs_chord::store::StoreEngine::open_with_outbox(db, true).await?;
    assert!(store.meta().await?.outbox);
    store.commit(Vec::new()).await?;
    assert_eq!(store::read_outbox(store.database(), 0, 10).await?.len(), 1);
    store.database().close().await?;

    let db = SqliteDatabase::open(&path, Options::default()).await?;
    let store = pi_rs_chord::store::StoreEngine::open_with_outbox(db, false).await?;
    let meta = store.meta().await?;
    assert!(!meta.outbox);
    assert_eq!(meta.outbox_floor, 0);
    assert!(
        store::read_outbox(store.database(), 1, 10)
            .await?
            .is_empty()
    );
    store.commit(Vec::new()).await?;
    let after = store.meta().await?;
    assert_eq!(after.last_seq, 2);
    assert_eq!(after.outbox_floor, 0);
    assert!(
        store::read_outbox(store.database(), 2, 10)
            .await?
            .is_empty()
    );
    store.database().close().await
}

#[tokio::test]
async fn filesystem_remote_serializes_concurrent_slot_creations() -> Result<()> {
    use pi_rs_chord::sync::{AsyncRemote, BatchInfo, Body};

    struct GatedReader {
        started: Option<std::sync::mpsc::Sender<()>>,
        release: Option<std::sync::mpsc::Receiver<()>>,
        bytes: Vec<u8>,
        done: bool,
    }
    impl Read for GatedReader {
        fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
            if let Some(tx) = self.started.take() {
                let _ = tx.send(());
            }
            if let Some(rx) = self.release.take() {
                let _ = rx.recv();
            }
            if self.done {
                return Ok(0);
            }
            self.done = true;
            let n = out.len().min(self.bytes.len());
            out[..n].copy_from_slice(&self.bytes[..n]);
            Ok(n)
        }
    }

    // 1. Deterministic serialization proof: `GatedReader::read` only runs after `put_batch`
    //    acquires the per-session lock, so the second writer must block until the first commits.
    let dir = tempfile::tempdir()?;
    let remote = FileSystemSyncRemote::new(dir.path());
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let first_remote = remote.clone();
    let first_handle = std::thread::spawn(move || {
        first_remote.put_batch(
            "session",
            0,
            5,
            "laptop",
            GatedReader {
                started: Some(started_tx),
                release: Some(release_rx),
                bytes: vec![1, 2, 3],
                done: false,
            },
            false,
        )
    });
    started_rx.recv().map_err(|_| pi_rs_chord::Error::Closed)?;

    let (second_done_tx, second_done_rx) = std::sync::mpsc::channel();
    let second_remote = remote.clone();
    let second_handle = std::thread::spawn(move || {
        let res = second_remote.put_batch("session", 0, 7, "desktop", &[4_u8, 5, 6][..], false);
        let _ = second_done_tx.send(());
        res
    });
    // The second writer must not overtake while the first still holds the per-session lock.
    assert!(
        second_done_rx
            .recv_timeout(std::time::Duration::from_millis(40))
            .is_err(),
        "second slot creation completed while first still held the session lock"
    );
    release_tx
        .send(())
        .map_err(|_| pi_rs_chord::Error::Closed)?;

    let first = first_handle
        .join()
        .map_err(|_| pi_rs_chord::Error::Closed)??;
    let second = second_handle
        .join()
        .map_err(|_| pi_rs_chord::Error::Closed)??;
    assert_eq!(first, PutBatchResult::Created);
    assert_eq!(
        second,
        PutBatchResult::Exists {
            to: 5,
            device: "laptop".into(),
        }
    );

    let listing = remote.list("session")?;
    assert_eq!(listing.batches.len(), 1);
    assert_eq!(listing.batches[0].after, 0);
    assert_eq!(listing.batches[0].to, 5);
    assert_eq!(listing.batches[0].device, "laptop");

    // 2. Concurrent `AsyncRemote::put_batch` race: regardless of scheduling order, exactly one
    //    wins with `Created` and the other observes `Exists` referencing the winner.
    let (a, b) = tokio::join!(
        AsyncRemote::put_batch(
            &remote,
            "async-session".into(),
            BatchInfo {
                after: 0,
                to: 5,
                device: "laptop".into(),
                archive: None,
                folded: None,
            },
            Body::from_bytes(vec![1, 2, 3]),
        ),
        AsyncRemote::put_batch(
            &remote,
            "async-session".into(),
            BatchInfo {
                after: 0,
                to: 7,
                device: "desktop".into(),
                archive: None,
                folded: None,
            },
            Body::from_bytes(vec![4, 5, 6]),
        ),
    );
    let (a, b) = (a?, b?);
    let async_listing = remote.list("async-session")?;
    assert_eq!(async_listing.batches.len(), 1);
    let winner = &async_listing.batches[0];
    assert!(
        (a == PutBatchResult::Created
            && b == PutBatchResult::Exists {
                to: 5,
                device: "laptop".into(),
            }
            && winner.to == 5
            && winner.device == "laptop")
            || (b == PutBatchResult::Created
                && a == PutBatchResult::Exists {
                    to: 7,
                    device: "desktop".into(),
                }
                && winner.to == 7
                && winner.device == "desktop"),
        "unexpected concurrent AsyncRemote::put_batch results: a={a:?}, b={b:?}, winner={winner:?}"
    );
    Ok(())
}

#[test]
fn filesystem_remote_maintains_and_falls_back_from_head_file() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let remote = FileSystemSyncRemote::new(dir.path());
    assert_eq!(
        remote.put_batch("session", 0, 5, "laptop", &[1_u8, 2, 3][..], false)?,
        PutBatchResult::Created
    );
    assert_eq!(
        remote.put_batch("session", 5, 9, "laptop", &[4_u8, 5, 6][..], false)?,
        PutBatchResult::Created
    );
    assert_eq!(
        remote.put_batch("session", 3, 12, "laptop", &[7_u8][..], false)?,
        PutBatchResult::NotHead { head: 9 }
    );

    let head_path = dir.path().join("session/head.json");
    let head_json: serde_json::Value = serde_json::from_slice(&std::fs::read(&head_path)?)?;
    assert_eq!(head_json, json!({"head": 9}));

    // Simulated crash between writing slot 5->9 and updating head.json: head.json lags at 5.
    std::fs::write(&head_path, br#"{"head":5}"#)?;
    assert_eq!(
        remote.put_batch("session", 3, 12, "laptop", &[7_u8][..], false)?,
        PutBatchResult::NotHead { head: 9 }
    );

    // Legacy directory without head.json falls back to walking slots.
    std::fs::remove_file(&head_path)?;
    let sessions = remote.sessions()?;
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].1, 9);
    assert_eq!(
        remote.put_batch("session", 9, 12, "laptop", &[8_u8][..], false)?,
        PutBatchResult::Created
    );
    let updated_head: serde_json::Value = serde_json::from_slice(&std::fs::read(&head_path)?)?;
    assert_eq!(updated_head, json!({"head": 12}));
    Ok(())
}

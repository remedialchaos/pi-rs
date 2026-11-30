//! Read-plan trust boundaries and store-step live publication contracts.

#[tokio::test]
async fn live_decoder_can_close_its_query_without_deadlock_or_stale_publication() -> Result<()> {
    use pi_rs_chord::json::JsonValue;
    use std::sync::atomic::AtomicBool;
    let db = SqliteDatabase::open(":memory:", Options::default()).await?;
    let engine = StoreEngine::open(db.clone()).await?;
    let table = items()?;
    let mut writes = table.declaration("app")?;
    writes.push(table.put("app", json!({"id":"a","group_id":"g","n":1}))?);
    engine.commit(writes).await?;
    let live = engine.live_query(LiveShape::Rows {
        range: ReadRange {
            limit: 2,
            ..Default::default()
        },
        paged: false,
    })?;
    let completed = Arc::new(AtomicBool::new(false));
    let observed = completed.clone();
    let closing = live.clone();
    live.read_mapped(
        &engine,
        plan(Query::new("app", table)?)?,
        Context::background(),
        move |_, _| {
            let (send, receive) = std::sync::mpsc::channel();
            let closing = closing.clone();
            std::thread::spawn(move || {
                closing.close("closed during decode");
                let _ = send.send(());
            });
            // A bounded wait makes the original lock inversion fail instead of hanging the suite.
            if receive
                .recv_timeout(std::time::Duration::from_secs(1))
                .is_ok()
            {
                observed.store(true, Ordering::SeqCst);
            }
            Ok(JsonValue::from_serde(json!("stale")))
        },
    )
    .await?;
    assert!(
        completed.load(Ordering::SeqCst),
        "decoder ran under the query mutex"
    );
    assert!(
        live.value().is_err(),
        "a closed query published a stale decoded value"
    );
    db.close().await
}
use indexmap::IndexMap;
use pi_rs_chord::{
    Result,
    context::Context,
    sqlite::{Options, SqliteDatabase},
    store::{
        Bindings, Bound, ColumnRecord, ColumnSet, ColumnType, Joined, LiveShape, Projection, Query,
        ReadPlan, ReadRange, ReadRole, StoreEngine, TableDefinition, WhereNode,
    },
};
use rusqlite::{params_from_iter, types::Value as SqlValue};
use serde_json::json;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};
fn items() -> Result<TableDefinition> {
    TableDefinition::new(
        "items",
        1,
        IndexMap::from([
            ("id".into(), ColumnRecord::new(ColumnType::Str)),
            ("group_id".into(), ColumnRecord::new(ColumnType::Str)),
            ("n".into(), ColumnRecord::new(ColumnType::Int)),
        ]),
        vec!["id".into()],
        IndexMap::from([("by_group".into(), vec!["group_id".into()])]),
    )
}
fn groups() -> Result<TableDefinition> {
    TableDefinition::new(
        "groups",
        1,
        IndexMap::from([
            ("id".into(), ColumnRecord::new(ColumnType::Str)),
            ("name".into(), ColumnRecord::new(ColumnType::Str)),
        ]),
        vec!["id".into()],
        IndexMap::new(),
    )
}
fn plan(query: Query) -> Result<ReadPlan> {
    ReadPlan::new(
        query,
        None,
        Projection::default(),
        false,
        Bindings::default(),
    )
}
#[tokio::test]
async fn joined_exists_reads_ranges_counts_and_probes_validate_current_bindings() -> Result<()> {
    let db = SqliteDatabase::open(":memory:", Options::default()).await?;
    let engine = StoreEngine::open(db.clone()).await?;
    let items = items()?;
    let groups = groups()?;
    let mut writes = items.declaration("app")?;
    writes.extend(groups.declaration("app")?);
    writes.extend([
        groups.put("app", json!({"id":"g","name":"one"}))?,
        groups.put("app", json!({"id":"h","name":"two"}))?,
        items.put("app", json!({"id":"a","group_id":"g","n":1}))?,
        items.put("app", json!({"id":"b","group_id":"h","n":2}))?,
        items.put("app", json!({"id":"c","group_id":"missing","n":3}))?,
    ]);
    engine.commit(writes).await?;
    let set = ColumnSet::new("groups", groups.columns.clone(), groups.key.clone(), vec![])?;
    let mut bindings = Bindings::default();
    bindings.bind(
        &set,
        Bound {
            table: "app:groups".into(),
            definition: groups.clone(),
        },
    )?;
    let mut query = Query::new("app", items.clone())?;
    query.condition = Some(WhereNode::Exists((
        "groups".into(),
        vec![("id".into(), "group_id".into())],
        Some(Box::new(WhereNode::Eq(("name".into(), json!("one"))))),
    )));
    let exists = ReadPlan::new(query, None, Projection::default(), false, bindings.clone())?;
    assert_eq!(exists.uses[1].role, ReadRole::Exists);
    assert!(exists.uses[1].keyed);
    let rows = db
        .call(move |c| {
            exists.read(
                c,
                &ReadRange {
                    limit: 10,
                    ..Default::default()
                },
            )
        })
        .await?;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["id"], SqlValue::Text("a".into()));
    let joined = ReadPlan::new(
        Query::new("app", items.clone())?,
        Some(Joined {
            set: set.clone(),
            pairs: vec![("id".into(), "group_id".into())],
        }),
        Projection {
            reads: Some(vec!["n".into()]),
            partner_reads: Some(vec!["name".into()]),
        },
        false,
        bindings.clone(),
    )?;
    assert!(
        joined
            .select(&ReadRange {
                after: Some(vec![SqlValue::Null]),
                ..Default::default()
            })
            .is_err()
    );
    let statement = joined.probe(
        &ReadRange {
            after: Some(vec![SqlValue::Text("a".into())]),
            through: Some(vec![SqlValue::Text("b".into())]),
            limit: 1,
        },
        &["id".into()],
        &[SqlValue::Text("b".into())],
    )?;
    let probe = db
        .call(move |c| {
            Ok(
                c.query_row(&statement.sql, params_from_iter(statement.params), |r| {
                    r.get::<_, i64>(0)
                })?,
            )
        })
        .await?;
    assert_eq!(probe, 1);
    let counted = joined.count()?;
    let count = db
        .call(move |c| {
            Ok(
                c.query_row(&counted.sql, params_from_iter(counted.params), |r| {
                    r.get::<_, i64>(0)
                })?,
            )
        })
        .await?;
    assert_eq!(count, 2);
    let rows = db
        .call(move |c| {
            joined.read(
                c,
                &ReadRange {
                    after: Some(vec![SqlValue::Text("a".into())]),
                    through: Some(vec![SqlValue::Text("b".into())]),
                    limit: 4,
                },
            )
        })
        .await?;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["groups:name"], SqlValue::Text("two".into()));
    assert_eq!(rows[0]["group_id"], SqlValue::Text("h".into()));
    assert!(
        ReadPlan::new(
            Query::new("app", items.clone())?,
            Some(Joined {
                set: set.clone(),
                pairs: vec![("name".into(), "group_id".into())]
            }),
            Projection::default(),
            false,
            bindings.clone()
        )
        .is_err()
    );
    bindings.unbind("groups");
    assert!(bindings.get("groups").is_err());
    let mut bad = groups.clone();
    bad.columns
        .insert("name".into(), ColumnRecord::new(ColumnType::Int));
    assert!(
        bindings
            .bind(
                &set,
                Bound {
                    table: "app:groups".into(),
                    definition: bad
                }
            )
            .is_err()
    );
    db.close().await
}
#[tokio::test]
async fn live_windows_reuse_unchanged_rows_switch_atomically_and_close() -> Result<()> {
    let db = SqliteDatabase::open(":memory:", Options::default()).await?;
    let engine = StoreEngine::open(db.clone()).await?;
    let table = items()?;
    engine.commit(table.declaration("app")?).await?;
    let window = engine.live_query(LiveShape::Rows {
        range: ReadRange {
            limit: 2,
            ..Default::default()
        },
        paged: false,
    })?;
    let count = engine.live_query(LiveShape::Count)?;
    let ctx = Context::background();
    let p = plan(Query::new("app", table.clone())?)?;
    window.read(&engine, p.clone(), ctx.clone()).await?;
    count.read(&engine, p.clone(), ctx.clone()).await?;
    let seen = Arc::new(Mutex::new(vec![]));
    let out = seen.clone();
    let counted = count.clone();
    let _subscription = window.source().subscribe(
        move |_, _| {
            out.lock()
                .map_err(|_| pi_rs_chord::Error::Closed)?
                .push(counted.value()?.to_json().to_serde()?);
            Ok(())
        },
        |_| {},
    );
    engine
        .commit(vec![
            table.put("app", json!({"id":"a","group_id":"g","n":1}))?,
            table.put("app", json!({"id":"b","group_id":"g","n":2}))?,
            table.put("app", json!({"id":"c","group_id":"g","n":3}))?,
        ])
        .await?;
    assert_eq!(window.value()?.elements().map(<[_]>::len), Some(2));
    assert_eq!(count.value()?.to_json().to_serde()?, json!(3));
    assert_eq!(
        seen.lock().map_err(|_| pi_rs_chord::Error::Closed)?.last(),
        Some(&json!(3))
    );
    let first = window
        .value()?
        .elements()
        .and_then(|r| r.first())
        .cloned()
        .ok_or(pi_rs_chord::Error::Closed)?;
    engine
        .commit(vec![
            table.put("app", json!({"id":"b","group_id":"g","n":5}))?,
        ])
        .await?;
    assert!(
        window
            .value()?
            .elements()
            .and_then(|r| r.first())
            .is_some_and(|r| r.ptr_eq(&first))
    );
    // Rebinding keeps the old value until the queued SQL load adopts its replacement.
    let future = window.read(
        &engine,
        plan(Query::new("app", table.clone())?.filter(WhereNode::Gt(("n".into(), json!(3))))?)?,
        ctx.clone(),
    );
    future.await?;
    assert_eq!(
        window.value()?.to_json().to_serde()?,
        json!([{"id":"b","group_id":"g","n":5}])
    );
    let calls = Arc::new(AtomicUsize::new(0));
    let changed = calls.clone();
    let _sub = window.source().subscribe(
        move |_, _| {
            changed.fetch_add(1, Ordering::SeqCst);
            Ok(())
        },
        |_| {},
    );
    window.close("released");
    engine
        .commit(vec![
            table.put("app", json!({"id":"d","group_id":"g","n":9}))?,
        ])
        .await?;
    assert!(window.value().is_err());
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    db.close().await
}

#[tokio::test]
async fn shared_reads_separate_cursors_through_bounds_and_paged_flag() -> Result<()> {
    use pi_rs_chord::{
        json::JsonValue,
        store::shared_read::{DecodeRow, ReadOutcome, SharedReads, shared_read_key},
    };

    let db = SqliteDatabase::open(":memory:", Options::default()).await?;
    let engine = StoreEngine::open(db.clone()).await?;
    let table = items()?;
    let mut writes = table.declaration("app")?;
    for (id, n) in [("a", 1), ("b", 2), ("c", 3), ("d", 4)] {
        writes.push(table.put("app", json!({"id": id, "group_id": "g", "n": n}))?);
    }
    engine.commit(writes).await?;

    let args_ab = JsonValue::parse(r#"{"a":1,"b":2}"#)?;
    let args_ba = JsonValue::parse(r#"{"b":2,"a":1}"#)?;

    let first_page = LiveShape::Rows {
        range: ReadRange {
            after: None,
            through: None,
            limit: 2,
        },
        paged: false,
    };
    let after_a = LiveShape::Rows {
        range: ReadRange {
            after: Some(vec![SqlValue::Text("a".into())]),
            through: None,
            limit: 2,
        },
        paged: false,
    };
    let through_b = LiveShape::Rows {
        range: ReadRange {
            after: None,
            through: Some(vec![SqlValue::Text("b".into())]),
            limit: 2,
        },
        paged: false,
    };
    let paged_first = LiveShape::Rows {
        range: ReadRange {
            after: None,
            through: None,
            limit: 2,
        },
        paged: true,
    };
    let typed_int = LiveShape::Rows {
        range: ReadRange {
            after: Some(vec![SqlValue::Integer(1)]),
            through: None,
            limit: 2,
        },
        paged: false,
    };
    let typed_str = LiveShape::Rows {
        range: ReadRange {
            after: Some(vec![SqlValue::Text("1".into())]),
            through: None,
            limit: 2,
        },
        paged: false,
    };

    // Identical shape with reordered JSON object keys shares one key.
    assert_eq!(
        shared_read_key(&after_a, &args_ab)?,
        shared_read_key(&after_a, &args_ba)?
    );
    // Distinct cursors, through bounds, paged flags, and SQL value types never collide.
    let distinct = [
        shared_read_key(&first_page, &args_ab)?,
        shared_read_key(&after_a, &args_ab)?,
        shared_read_key(&through_b, &args_ab)?,
        shared_read_key(&paged_first, &args_ab)?,
        shared_read_key(&typed_int, &args_ab)?,
        shared_read_key(&typed_str, &args_ab)?,
    ];
    let unique: std::collections::HashSet<&String> = distinct.iter().collect();
    assert_eq!(unique.len(), distinct.len());

    let shared = SharedReads::new(engine.clone());
    let make_build = || {
        let p = plan(Query::new("app", table.clone())?)?;
        let decode: DecodeRow = Arc::new(|row, _| {
            let id = match row.get("id") {
                Some(SqlValue::Text(s)) => s.clone(),
                _ => String::new(),
            };
            Ok(JsonValue::String(id.into()))
        });
        Ok::<_, pi_rs_chord::Error>((p, decode))
    };

    let r_first = shared.get_or_open(&args_ab, first_page, make_build)?;
    let r_after = shared.get_or_open(&args_ab, after_a, make_build)?;
    let r_through = shared.get_or_open(&args_ab, through_b, make_build)?;
    let r_paged = shared.get_or_open(&args_ab, paged_first, make_build)?;

    assert!(!Arc::ptr_eq(&r_first, &r_after));
    assert!(!Arc::ptr_eq(&r_first, &r_through));
    assert!(!Arc::ptr_eq(&r_first, &r_paged));
    assert!(!Arc::ptr_eq(&r_after, &r_paged));
    assert_eq!(shared.active_count(), 4);

    let capture = |read: &Arc<pi_rs_chord::store::shared_read::SharedRead>| -> Result<(
        Arc<Mutex<Option<JsonValue>>>,
        pi_rs_chord::store::shared_read::SharedSubscription,
    )> {
        let slot = Arc::new(Mutex::new(None));
        let out = slot.clone();
        let sub = read.subscribe(
            move |outcome, _| {
                if let ReadOutcome::Value(rev) = outcome {
                    *out.lock().unwrap_or_else(|e| e.into_inner()) = Some(rev.to_json());
                }
            },
            &Context::background(),
        )?;
        Ok((slot, sub))
    };

    let (v_first, mut s_first) = capture(&r_first)?;
    let (v_after, mut s_after) = capture(&r_after)?;
    let (v_through, mut s_through) = capture(&r_through)?;
    let (v_paged, mut s_paged) = capture(&r_paged)?;
    s_first.settled().await;
    s_after.settled().await;
    s_through.settled().await;
    s_paged.settled().await;

    let read_val = |slot: &Arc<Mutex<Option<JsonValue>>>| -> Result<serde_json::Value> {
        slot.lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .ok_or(pi_rs_chord::Error::Closed)?
            .to_serde()
    };
    assert_eq!(read_val(&v_first)?, json!(["a", "b"]));
    assert_eq!(read_val(&v_after)?, json!(["b", "c"]));
    assert_eq!(read_val(&v_through)?, json!(["a", "b"]));
    assert_eq!(
        read_val(&v_paged)?,
        json!({"rows": ["a", "b"], "more": true})
    );

    drop(s_first);
    drop(s_after);
    drop(s_through);
    drop(s_paged);
    assert_eq!(shared.active_count(), 0);
    db.close().await
}

#[tokio::test]
async fn read_plan_query_and_outbox_use_bound_limit_without_repreparing() -> Result<()> {
    use pi_rs_chord::{sqlite::BOUND_LIMIT, store};
    use rusqlite::StatementStatus;

    let db = SqliteDatabase::open(":memory:", Options::default()).await?;
    let engine = StoreEngine::open_with_outbox(db.clone(), true).await?;
    let table = items()?;
    engine.commit(table.declaration("app")?).await?;
    for (id, n) in [("a", 1), ("b", 2), ("c", 3), ("d", 4)] {
        engine
            .commit(vec![
                table.put("app", json!({"id": id, "group_id": "g", "n": n}))?,
            ])
            .await?;
    }

    // ReadPlan::select emits BOUND_LIMIT (LIMIT +?) and never bare LIMIT ?.
    let rp = plan(Query::new("app", table.clone())?)?;
    let stmt = rp.select(&ReadRange {
        limit: 2,
        ..Default::default()
    })?;
    assert!(stmt.sql.contains(BOUND_LIMIT), "sql: {}", stmt.sql);
    assert!(!stmt.sql.contains("LIMIT ?"), "sql: {}", stmt.sql);

    // Query::statement (via StoreEngine::read) uses BOUND_LIMIT and does not reprepare across limits.
    for limit in [1, 2, 3, 2] {
        let page = engine
            .read(Query::new("app", table.clone())?.with_limit(limit)?)
            .await?;
        assert_eq!(page.rows.len(), limit);
    }
    let (page_runs, page_reprepares) = db
        .call(move |c| {
            let sql = format!(
                "SELECT \"id\", \"group_id\", \"n\" FROM \"app:items\" ORDER BY \"id\" ASC {BOUND_LIMIT}"
            );
            let s = c.prepare_cached(&sql)?;
            Ok((
                s.get_status(StatementStatus::Run),
                s.get_status(StatementStatus::RePrepare),
            ))
        })
        .await?;
    assert_eq!(page_runs, 4);
    assert_eq!(page_reprepares, 0);

    // Outbox reads use BOUND_LIMIT and do not reprepare across varying limits.
    for limit in [1, 2, 5, 1] {
        let commits = store::read_outbox(&db, 0, limit).await?;
        assert!(!commits.is_empty());
    }
    let (outbox_runs, outbox_reprepares) = db
        .call(move |c| {
            let sql = format!(
                "SELECT seq,format,next_id,writes FROM chord_outbox WHERE seq>? ORDER BY seq {BOUND_LIMIT}"
            );
            let s = c.prepare_cached(&sql)?;
            Ok((
                s.get_status(StatementStatus::Run),
                s.get_status(StatementStatus::RePrepare),
            ))
        })
        .await?;
    assert_eq!(outbox_runs, 4);
    assert_eq!(outbox_reprepares, 0);

    db.close().await
}

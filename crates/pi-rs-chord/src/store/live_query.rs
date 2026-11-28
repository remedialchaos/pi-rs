//! Store-step read preparation and batched watchable adoption.
use super::{
    ColumnType, ReadPlan, ReadRange, ReadRole, StoreEngine, StoredRead,
    decoded_rows::{DecodedRows, RowKey},
    read_index::ReadIndex,
    skip::{self, KeptRows},
    step::Change,
    table::invalid,
};
use crate::{
    Result,
    context::{Context, lock},
    delta::Revision,
    json::JsonValue,
    sqlite::SqliteFuture,
    state::{Batch, Source},
};
use indexmap::{IndexMap, IndexSet};
use rusqlite::{Connection, params_from_iter, types::Value as SqlValue};
use std::{
    collections::HashSet,
    sync::{Arc, Mutex, Weak},
};
type Decode = Arc<dyn Fn(&StoredRead, &Context) -> Result<JsonValue> + Send + Sync>;
#[derive(Clone, Debug)]
pub enum LiveShape {
    Rows { range: ReadRange, paged: bool },
    Count,
}
struct Target {
    plan: ReadPlan,
    context: Context,
    decode: Decode,
}
struct State {
    generation: u64,
    target: Option<Arc<Target>>,
    decoded: DecodedRows,
    kept: Option<KeptRows>,
    closed: bool,
}
pub(crate) struct LiveInner {
    id: u64,
    source: Source,
    shape: LiveShape,
    state: Mutex<State>,
    index: Option<Arc<Mutex<ReadIndex>>>,
}
impl Drop for LiveInner {
    fn drop(&mut self) {
        if let Some(index) = &self.index {
            lock(index).remove(self.id);
        }
    }
}
#[derive(Clone)]
pub struct LiveQuery(Arc<LiveInner>);
enum Run {
    Rows(Vec<StoredRead>, Option<KeptRows>, bool),
    Count(i64),
}
pub(crate) struct LiveRun {
    live: Arc<LiveInner>,
    generation: u64,
    target: Arc<Target>,
    result: Result<Run>,
}
impl LiveQuery {
    pub(crate) fn new_with_index(
        id: u64,
        batch: Batch,
        shape: LiveShape,
        index: Option<Arc<Mutex<ReadIndex>>>,
    ) -> Result<Self> {
        if let LiveShape::Rows { range, .. } = &shape
            && (range.limit == 0 || range.limit >= 9_007_199_254_740_991)
        {
            return Err(invalid("live query needs a bounded positive limit"));
        }
        Ok(Self(Arc::new(LiveInner {
            id,
            source: Source::framed(batch, "live query", |_| {}),
            shape,
            state: Mutex::new(State {
                generation: 0,
                target: None,
                decoded: DecodedRows::new(),
                kept: None,
                closed: false,
            }),
            index,
        })))
    }
    pub fn source(&self) -> Source {
        self.0.source.clone()
    }
    pub fn value(&self) -> Result<Revision> {
        self.0.source.value()
    }
    pub(crate) fn weak(&self) -> Weak<LiveInner> {
        Arc::downgrade(&self.0)
    }
    pub fn read(&self, engine: &StoreEngine, plan: ReadPlan, context: Context) -> SqliteFuture<()> {
        let definitions = plan.clone();
        self.read_mapped(engine, plan, context, move |row, _| {
            decode_row(&definitions, row)
        })
    }
    pub fn read_mapped(
        &self,
        engine: &StoreEngine,
        plan: ReadPlan,
        context: Context,
        decode: impl Fn(&StoredRead, &Context) -> Result<JsonValue> + Send + Sync + 'static,
    ) -> SqliteFuture<()> {
        let is_count = matches!(self.0.shape, LiveShape::Count);
        let registered = {
            let mut state = lock(&self.0.state);
            if state.closed {
                false
            } else {
                state.generation = state.generation.wrapping_add(1);
                state.target = Some(Arc::new(Target {
                    plan: plan.clone(),
                    context,
                    decode: Arc::new(decode),
                }));
                state.decoded.reset();
                state.kept = None;
                true
            }
        };
        if registered && let Some(index) = &self.0.index {
            let mut idx = lock(index);
            idx.remove(self.0.id);
            idx.add(self.0.id, &plan, is_count, None);
        }
        let live = self.0.clone();
        let engine = engine.clone();
        engine.database().clone().call(move |c| {
            if let Some(run) = prepare_one(c, live) {
                engine.adopt_live(vec![run])?;
            }
            Ok(())
        })
    }
    pub fn fail(&self, error: impl Into<String>, context: &Context) -> Result<()> {
        {
            let mut state = lock(&self.0.state);
            state.generation = state.generation.wrapping_add(1);
            state.target = None;
            state.decoded.reset();
            state.kept = None;
        }
        if let Some(index) = &self.0.index {
            lock(index).remove(self.0.id);
        }
        self.0.source.fail(error, context)
    }
    pub fn close(&self, error: impl Into<String>) {
        {
            let mut state = lock(&self.0.state);
            state.closed = true;
            state.target = None;
            state.decoded.reset();
            state.kept = None;
        }
        if let Some(index) = &self.0.index {
            lock(index).remove(self.0.id);
        }
        self.0.source.detach(error);
    }
}
fn decode_row(plan: &ReadPlan, row: &StoredRead) -> Result<JsonValue> {
    let mut output = serde_json::Map::new();
    for (name, value) in row {
        if name.ends_with("$v") {
            continue;
        }
        let (definition, local) = if let Some(joined) = &plan.joined
            && let Some(n) = name.strip_prefix(&format!("{}:", joined.set.name))
        {
            (&plan.bindings.get(&joined.set.name)?.definition, n)
        } else {
            (&plan.query.definition, name.as_str())
        };
        let column = definition
            .columns
            .get(local)
            .ok_or_else(|| invalid("unreadable projected column"))?;
        let value = match value {
            SqlValue::Null => continue,
            SqlValue::Integer(n) => {
                if column.kind == ColumnType::Bool {
                    serde_json::Value::Bool(*n == 1)
                } else {
                    serde_json::Value::from(*n)
                }
            }
            SqlValue::Real(n) => serde_json::Value::from(*n),
            SqlValue::Text(text) => {
                if column.kind == ColumnType::Json {
                    let Some(SqlValue::Integer(version)) = row.get(&format!("{name}$v")) else {
                        return Err(invalid("unreadable projected JSON version"));
                    };
                    if let Some(json) = definition.json.get(local) {
                        json.read(text, *version)?.to_serde()?
                    } else if Some(*version) == column.version {
                        serde_json::from_str(text)?
                    } else {
                        return Err(crate::data::ChordError::new(
                            "unavailable",
                            "JSON cell has no migration binding",
                        )
                        .into());
                    }
                } else if column.host.is_some() {
                    let host = definition
                        .hosts
                        .get(local)
                        .ok_or_else(|| invalid("host column needs runtime kind binding"))?;
                    let address = host.address_of_key(text)?;
                    serde_json::json!({"kind":address.kind,"params":address.params.to_serde()?,"key":address.key})
                } else {
                    serde_json::Value::String(text.clone())
                }
            }
            SqlValue::Blob(_) => return Err(invalid("blob in declared table")),
        };
        output.insert(name.clone(), value);
    }
    Ok(JsonValue::from_serde(serde_json::Value::Object(output)))
}
fn extract_kept(plan: &ReadPlan, rows: &[StoredRead], more: bool) -> Result<KeptRows> {
    let mut keys = HashSet::with_capacity(rows.len());
    for row in rows {
        keys.insert(RowKey::from_stored(&plan.query.definition.key, row)?);
    }
    let mut paired = Vec::with_capacity(plan.uses.len());
    for table_use in &plan.uses {
        if table_use.role == ReadRole::Own {
            paired.push(None);
            continue;
        }
        let Some(pairs) = &table_use.pairs else {
            paired.push(None);
            continue;
        };
        let mut set = HashSet::with_capacity(rows.len());
        for row in rows {
            set.insert(RowKey::from_stored(pairs, row)?);
        }
        paired.push(Some(set));
    }
    let past = if more && let Some(last) = rows.last() {
        let order_cols = plan.query.order_columns();
        let mut vals = Vec::with_capacity(order_cols.len());
        for col in order_cols {
            let val = last
                .get(&col)
                .ok_or_else(|| invalid(format!("missing order column {col}")))?;
            vals.push(val.clone());
        }
        Some(vals)
    } else {
        None
    };
    Ok(KeptRows {
        keys: Arc::new(keys),
        paired,
        past,
    })
}
fn prepare_one(c: &Connection, live: Arc<LiveInner>) -> Option<LiveRun> {
    let state = lock(&live.state);
    if state.closed {
        return None;
    }
    let target = state.target.clone()?;
    let generation = state.generation;
    drop(state);
    let result = (|| {
        target.plan.check(c)?;
        match &live.shape {
            LiveShape::Count => {
                let sql = target.plan.count()?;
                Ok(Run::Count(c.query_row(
                    &sql.sql,
                    params_from_iter(sql.params),
                    |r| r.get(0),
                )?))
            }
            LiveShape::Rows { range, .. } => {
                let mut fetched = range.clone();
                fetched.limit = range.limit + 1;
                let mut rows = target.plan.read(c, &fetched)?;
                let more = rows.len() > range.limit;
                rows.truncate(range.limit);
                let kept = extract_kept(&target.plan, &rows, more)?;
                Ok(Run::Rows(rows, Some(kept), more))
            }
        }
    })();
    Some(LiveRun {
        live,
        generation,
        target,
        result,
    })
}
pub(crate) fn prepare(
    c: &Connection,
    observers: &Mutex<IndexMap<u64, Weak<LiveInner>>>,
) -> Vec<LiveRun> {
    let lives = {
        let mut observers = lock(observers);
        observers.retain(|_, w| w.strong_count() > 0);
        observers
            .values()
            .filter_map(Weak::upgrade)
            .collect::<Vec<_>>()
    };
    lives
        .into_iter()
        .filter_map(|live| prepare_one(c, live))
        .collect()
}
pub(crate) fn prepare_for_changes(
    c: &Connection,
    observers: &Mutex<IndexMap<u64, Weak<LiveInner>>>,
    index: &Mutex<ReadIndex>,
    changes: &[Change],
) -> Vec<LiveRun> {
    if changes.is_empty() {
        return Vec::new();
    }
    let tables: IndexSet<&str> = changes.iter().map(Change::table).collect();
    let mut candidate_map: IndexMap<u64, Vec<&Change>> = IndexMap::new();
    {
        let mut idx = lock(index);
        for table in tables {
            if let Err(err) = idx.candidates(table, changes, c, &mut candidate_map) {
                drop(idx);
                let all = prepare(c, observers);
                let _ = err;
                return all;
            }
        }
    }
    let lives: Vec<(Arc<LiveInner>, Vec<&Change>)> = {
        let mut obs = lock(observers);
        obs.retain(|_, w| w.strong_count() > 0);
        candidate_map
            .into_iter()
            .filter_map(|(id, ch)| obs.get(&id).and_then(Weak::upgrade).map(|live| (live, ch)))
            .collect()
    };
    lives
        .into_iter()
        .filter_map(|(live, read_changes)| {
            let (plan, range, kept, closed) = {
                let state = lock(&live.state);
                let plan = state.target.as_ref().map(|t| t.plan.clone());
                let kept = state.kept.clone();
                let range = match &live.shape {
                    LiveShape::Rows { range, .. } => range.clone(),
                    LiveShape::Count => ReadRange::default(),
                };
                (plan, range, kept, state.closed)
            };
            if closed {
                return None;
            }
            if let Some(plan) = plan
                && matches!(
                    skip::skips(&plan, &range, kept.as_ref(), &read_changes, c),
                    Ok(true)
                )
            {
                return None;
            }
            prepare_one(c, live)
        })
        .collect()
}
pub(crate) fn adopt(runs: Vec<LiveRun>) -> Result<()> {
    for run in runs {
        let mut decoded_cache = {
            let mut state = lock(&run.live.state);
            if state.closed || state.generation != run.generation {
                continue;
            }
            std::mem::take(&mut state.decoded)
        };
        let target = &run.target;
        let context = &target.context;
        let mut next_kept: Option<KeptRows> = None;
        let result = match run.result {
            Err(error) => Err(error),
            Ok(Run::Count(n)) => {
                Revision::from_json(JsonValue::Number(n as f64)).map_err(crate::Error::from)
            }
            Ok(Run::Rows(rows, kept, more)) => {
                let decoded_res = decoded_cache.decode(
                    &target.plan.query.definition.key,
                    &rows,
                    context,
                    &|row, ctx| (target.decode)(row, ctx),
                );
                match decoded_res {
                    Err(error) => Err(error),
                    Ok(decoded) => {
                        next_kept = kept;
                        let rows_rev = Revision::array(decoded);
                        if matches!(run.live.shape, LiveShape::Rows { paged: true, .. }) {
                            let mut obj = IndexMap::new();
                            obj.insert(crate::json::JsonString::from("rows"), rows_rev);
                            match Revision::from_json(JsonValue::Bool(more)) {
                                Ok(more_rev) => {
                                    obj.insert(crate::json::JsonString::from("more"), more_rev);
                                    Ok(Revision::object(obj))
                                }
                                Err(error) => Err(error.into()),
                            }
                        } else {
                            Ok(rows_rev)
                        }
                    }
                }
            }
        };
        let mut kept_for_index = None;
        let update_state = {
            let mut state = lock(&run.live.state);
            // Decoders are user callbacks and can replace or close this target.
            if state.closed || state.generation != run.generation {
                false
            } else {
                state.decoded = decoded_cache;
                if let Some(kept) = next_kept {
                    kept_for_index = Some(kept.keys.clone());
                    state.kept = Some(kept);
                } else {
                    state.kept = None;
                }
                true
            }
        };
        if !update_state {
            continue;
        }
        if let Some(index) = &run.live.index {
            lock(index).update_kept(run.live.id, kept_for_index);
        }
        match result {
            Ok(revision) => run.live.source.set_revision(revision, context)?,
            Err(error) => run.live.source.fail(error.to_string(), context)?,
        }
    }
    Ok(())
}
pub(crate) fn close_all(observers: &Mutex<IndexMap<u64, Weak<LiveInner>>>) {
    for live in lock(observers).values().filter_map(Weak::upgrade) {
        LiveQuery(live).close("store closed");
    }
}

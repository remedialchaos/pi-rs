//! One typed SQL step shared by table mutations and document transactions.
use super::{
    OutboxCommit, StoreWrite, TableRecord, applier, read_meta,
    runtime::persist_commit,
    table::{invalid, safe, scalar},
};
use crate::Result;
use rusqlite::{Connection, params_from_iter, types::Value as SqlValue};
#[derive(Clone, Debug)]
pub(crate) enum Change {
    Put {
        table: String,
        key: Vec<SqlValue>,
    },
    Update {
        table: String,
        key: Vec<SqlValue>,
        assigned: Vec<String>,
    },
    Delete {
        table: String,
        key: Vec<SqlValue>,
    },
    Bulk {
        table: String,
        assigned: Option<Vec<String>>,
    },
}
impl Change {
    pub(crate) fn table(&self) -> &str {
        match self {
            Self::Put { table, .. }
            | Self::Update { table, .. }
            | Self::Delete { table, .. }
            | Self::Bulk { table, .. } => table,
        }
    }
}
pub(crate) fn change_for_write(
    tables: &applier::Catalog,
    write: &StoreWrite,
) -> Result<Option<Change>> {
    match write {
        StoreWrite::Put { table, row, .. } => {
            let record = tables
                .get(table)
                .ok_or_else(|| invalid("missing table for change tracking"))?;
            let key = record
                .key
                .iter()
                .map(|k| {
                    let col = record
                        .columns
                        .get(k)
                        .ok_or_else(|| invalid("missing key column"))?;
                    let val = row
                        .get(k)
                        .ok_or_else(|| invalid("missing key cell in put"))?;
                    scalar(col.kind, val)
                })
                .collect::<Result<Vec<_>>>()?;
            Ok(Some(Change::Put {
                table: table.clone(),
                key,
            }))
        }
        StoreWrite::Update {
            table, key, set, ..
        } => {
            let record = tables
                .get(table)
                .ok_or_else(|| invalid("missing table for change tracking"))?;
            let key_vals = record
                .key
                .iter()
                .map(|k| {
                    let col = record
                        .columns
                        .get(k)
                        .ok_or_else(|| invalid("missing key column"))?;
                    let val = key
                        .get(k)
                        .ok_or_else(|| invalid("missing key cell in update"))?;
                    scalar(col.kind, val)
                })
                .collect::<Result<Vec<_>>>()?;
            Ok(Some(Change::Update {
                table: table.clone(),
                key: key_vals,
                assigned: set.keys().cloned().collect(),
            }))
        }
        StoreWrite::Delete { table, key, .. } => {
            let record = tables
                .get(table)
                .ok_or_else(|| invalid("missing table for change tracking"))?;
            let key_vals = record
                .key
                .iter()
                .map(|k| {
                    let col = record
                        .columns
                        .get(k)
                        .ok_or_else(|| invalid("missing key column"))?;
                    let val = key
                        .get(k)
                        .ok_or_else(|| invalid("missing key cell in delete"))?;
                    scalar(col.kind, val)
                })
                .collect::<Result<Vec<_>>>()?;
            Ok(Some(Change::Delete {
                table: table.clone(),
                key: key_vals,
            }))
        }
        StoreWrite::UpdateWhere { table, set, .. } => Ok(Some(Change::Bulk {
            table: table.clone(),
            assigned: Some(set.keys().cloned().collect()),
        })),
        StoreWrite::DeleteWhere { table, .. } => Ok(Some(Change::Bulk {
            table: table.clone(),
            assigned: None,
        })),
        StoreWrite::Table { table, .. } | StoreWrite::Alter { table, .. } => {
            Ok(Some(Change::Bulk {
                table: table.clone(),
                assigned: None,
            }))
        }
        StoreWrite::Index { .. }
        | StoreWrite::DropIndex { .. }
        | StoreWrite::DocumentCreate { .. }
        | StoreWrite::DocumentChange { .. }
        | StoreWrite::DocumentRetire { .. }
        | StoreWrite::DocumentRevision { .. } => Ok(None),
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum WriteOrder {
    Retire,
    Create,
    Write,
}
pub struct Step<'a> {
    connection: &'a Connection,
    pub seq: i64,
    next_id: i64,
    outbox: bool,
    tables: applier::Catalog,
    writes: Vec<StoreWrite>,
    changes: Vec<Change>,
    pub created: Vec<i64>,
}
impl<'a> Step<'a> {
    pub fn new(connection: &'a Connection) -> Result<Self> {
        let meta = read_meta(connection)?;
        let seq = meta
            .last_seq
            .checked_add(1)
            .ok_or_else(|| invalid("store sequence overflow"))?;
        safe(seq, 1)?;
        Ok(Self {
            connection,
            seq,
            next_id: meta.next_id,
            outbox: meta.outbox,
            tables: applier::catalog(connection)?,
            writes: vec![],
            changes: vec![],
            created: vec![],
        })
    }
    pub fn table(&self, name: &str) -> Option<&TableRecord> {
        self.tables.get(name)
    }
    pub(super) fn tables(&self) -> &applier::Catalog {
        &self.tables
    }
    pub fn mint(&mut self) -> Result<i64> {
        let id = self.next_id;
        safe(id, 2)?;
        self.next_id = id
            .checked_add(1)
            .ok_or_else(|| invalid("document allocator overflow"))?;
        safe(self.next_id, 2)?;
        self.created.push(id);
        Ok(id)
    }
    pub fn apply(&mut self, mut write: StoreWrite) -> Result<()> {
        if let StoreWrite::DocumentCreate { record, .. } = &write {
            let next = record
                .id
                .checked_add(1)
                .ok_or_else(|| invalid("document allocator overflow"))?;
            safe(next, 2)?;
            self.next_id = self.next_id.max(next);
        }
        applier::apply_write(
            self.connection,
            &mut self.tables,
            self.seq,
            &mut write,
            false,
            false,
        )?;
        if let Some(change) = change_for_write(&self.tables, &write)? {
            self.changes.push(change);
        }
        self.writes.push(write);
        Ok(())
    }
    /// Reads see all typed writes already applied in this step. Values, never SQL fragments, carry parameters.
    pub fn read(&self, sql: &str, params: Vec<SqlValue>) -> Result<Vec<Vec<SqlValue>>> {
        let mut statement = self.connection.prepare_cached(sql)?;
        if !statement.readonly() {
            return Err(invalid("step reader cannot execute writes"));
        }
        let columns = statement.column_count();
        Ok(statement
            .query_map(params_from_iter(params), |r| {
                (0..columns)
                    .map(|i| r.get(i))
                    .collect::<rusqlite::Result<Vec<_>>>()
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    }
    pub fn finish(self) -> Result<OutboxCommit> {
        Ok(self.finish_with_changes()?.0)
    }
    pub(crate) fn finish_with_changes(self) -> Result<(OutboxCommit, Vec<Change>)> {
        applier::write_catalog(self.connection, &self.tables)?;
        let commit = OutboxCommit {
            seq: self.seq,
            next_id: self.next_id,
            writes: self
                .writes
                .iter()
                .map(serde_json::to_value)
                .collect::<std::result::Result<Vec<_>, _>>()?,
        };
        persist_commit(self.connection, &commit, self.outbox)?;
        Ok((commit, self.changes))
    }
}
/// A staged mutation serializes its wire form before admission. SQL and in-memory adoption remain separate.
pub struct StagedSql {
    writes: Vec<StoreWrite>,
    order: WriteOrder,
}
impl StagedSql {
    pub fn new(writes: Vec<StoreWrite>, order: WriteOrder) -> Result<Self> {
        for write in &writes {
            serde_json::to_string(write)?;
        }
        Ok(Self { writes, order })
    }
}
impl crate::documents::Staged for StagedSql {
    fn persistent(&self) -> bool {
        true
    }
    fn order(&self) -> WriteOrder {
        self.order
    }
    fn apply(&self, step: &mut Step<'_>) -> Result<()> {
        for write in &self.writes {
            step.apply(write.clone())?;
        }
        Ok(())
    }
    fn adopt(&self) -> Result<()> {
        Ok(())
    }
}

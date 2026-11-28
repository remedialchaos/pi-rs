//! Per-table commit index mapping live queries to kept row keys and fixed-column value buckets.

use super::{ReadPlan, ReadRole, decoded_rows::RowKey, step::Change, table::quote};
use crate::Result;
use indexmap::{IndexMap, IndexSet};
use rusqlite::{Connection, OptionalExtension, params_from_iter, types::Value as SqlValue};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

const COMBINATIONS: usize = 32;

#[derive(Clone, Debug)]
enum Filed {
    One(u64),
    Many(IndexSet<u64>),
}

impl Filed {
    fn insert(&mut self, read_id: u64) {
        match self {
            Self::One(existing) => {
                if *existing != read_id {
                    let mut set = IndexSet::new();
                    set.insert(*existing);
                    set.insert(read_id);
                    *self = Self::Many(set);
                }
            }
            Self::Many(set) => {
                set.insert(read_id);
            }
        }
    }

    fn remove(&mut self, read_id: u64) -> bool {
        match self {
            Self::One(existing) => *existing == read_id,
            Self::Many(set) => {
                set.shift_remove(&read_id);
                set.is_empty()
            }
        }
    }

    fn extend_ids<'a>(&self, out: &mut IndexMap<u64, Vec<&'a Change>>, change: &'a Change) {
        match self {
            Self::One(read_id) => push_change(out, *read_id, change),
            Self::Many(set) => {
                for &read_id in set {
                    push_change(out, read_id, change);
                }
            }
        }
    }
}

fn push_change<'a>(out: &mut IndexMap<u64, Vec<&'a Change>>, read_id: u64, change: &'a Change) {
    let list = out.entry(read_id).or_default();
    let ptr_same = list.last().is_some_and(|prev| std::ptr::eq(*prev, change));
    if !ptr_same {
        list.push(change);
    }
}

struct Group {
    name: String,
    columns: Vec<String>,
    by_values: HashMap<RowKey, Filed>,
}

struct LookupCache {
    changes: u64,
    sql: Option<String>,
}

#[derive(Default)]
struct TableIndex {
    key: Option<Vec<String>>,
    unindexed: IndexSet<u64>,
    groups: IndexMap<String, Group>,
    kept: HashMap<RowKey, Filed>,
    changes: u64,
    lookup: Option<LookupCache>,
}

impl TableIndex {
    fn group(&mut self, columns: &[String]) -> &mut Group {
        let name = columns.join(",");
        if !self.groups.contains_key(&name) {
            self.groups.insert(
                name.clone(),
                Group {
                    name: name.clone(),
                    columns: columns.to_vec(),
                    by_values: HashMap::new(),
                },
            );
            self.changes = self.changes.wrapping_add(1);
        }
        self.groups
            .get_mut(&name)
            // INFALLIBLE: inserted immediately above when absent
            .unwrap()
    }

    fn drop_group_if_empty(&mut self, name: &str) {
        if self
            .groups
            .get(name)
            .is_some_and(|group| group.by_values.is_empty())
        {
            self.groups.shift_remove(name);
            self.changes = self.changes.wrapping_add(1);
        }
    }

    fn is_empty(&self) -> bool {
        self.unindexed.is_empty() && self.groups.is_empty() && self.kept.is_empty()
    }

    fn lookup_sql(&mut self, table: &str) -> Option<String> {
        if let Some(cached) = &self.lookup
            && cached.changes == self.changes
        {
            return cached.sql.clone();
        }
        let key = self.key.as_deref()?;
        let mut columns = IndexSet::<String>::new();
        for group in self.groups.values() {
            for col in &group.columns {
                columns.insert(col.clone());
            }
        }
        let sql = if columns.iter().all(|col| key.contains(col)) {
            None
        } else {
            let select = columns
                .iter()
                .map(|c| quote(c))
                .collect::<Vec<_>>()
                .join(", ");
            let where_clause = key
                .iter()
                .map(|c| format!("{} = ?", quote(c)))
                .collect::<Vec<_>>()
                .join(" AND ");
            Some(format!(
                "SELECT {select} FROM {} WHERE {where_clause}",
                quote(table)
            ))
        };
        self.lookup = Some(LookupCache {
            changes: self.changes,
            sql: sql.clone(),
        });
        sql
    }
}

struct Filing {
    table: String,
    uses: Vec<String>,
    group_name: String,
    identities: Vec<RowKey>,
    kept: Option<Arc<HashSet<RowKey>>>,
}

#[derive(Default)]
pub(crate) struct ReadIndex {
    tables: HashMap<String, TableIndex>,
    filings: HashMap<u64, Filing>,
}

struct Bucket {
    columns: Vec<String>,
    identities: Vec<RowKey>,
}

fn bucket_of(plan: &ReadPlan, is_count: bool) -> Option<Bucket> {
    if is_count {
        return None;
    }
    let own_count = plan
        .uses
        .iter()
        .filter(|u| u.table == plan.query.table)
        .count();
    if own_count > 1 {
        return None;
    }
    let mut terms = plan.equalities.clone();
    if terms.len() > 1 {
        terms.sort_by(|(a, _), (b, _)| a.cmp(b));
    }
    let mut columns = Vec::new();
    let mut combinations: Vec<Vec<SqlValue>> = vec![Vec::new()];
    for (column, values) in terms {
        if values.is_empty() || combinations.len().saturating_mul(values.len()) > COMBINATIONS {
            continue;
        }
        columns.push(column);
        let mut next = Vec::with_capacity(combinations.len() * values.len());
        for prefix in &combinations {
            for value in &values {
                let mut entry = prefix.clone();
                entry.push(value.clone());
                next.push(entry);
            }
        }
        combinations = next;
    }
    if columns.is_empty() {
        return None;
    }
    let mut seen = IndexSet::new();
    let mut identities = Vec::with_capacity(combinations.len());
    for combo in combinations {
        let key = RowKey::from_values(&combo);
        if seen.insert(key.clone()) {
            identities.push(key);
        }
    }
    Some(Bucket {
        columns,
        identities,
    })
}

fn add_filed<K: std::cmp::Eq + std::hash::Hash>(map: &mut HashMap<K, Filed>, key: K, read_id: u64) {
    match map.get_mut(&key) {
        Some(filed) => filed.insert(read_id),
        None => {
            map.insert(key, Filed::One(read_id));
        }
    }
}

fn remove_filed<K: std::cmp::Eq + std::hash::Hash>(
    map: &mut HashMap<K, Filed>,
    key: &K,
    read_id: u64,
) {
    let remove = match map.get_mut(key) {
        Some(filed) => filed.remove(read_id),
        None => false,
    };
    if remove {
        map.remove(key);
    }
}

impl ReadIndex {
    pub(crate) fn add(
        &mut self,
        read_id: u64,
        plan: &ReadPlan,
        is_count: bool,
        kept: Option<Arc<HashSet<RowKey>>>,
    ) {
        let bucket = bucket_of(plan, is_count);
        let uses: Vec<String> = plan.uses.iter().map(|u| u.table.clone()).collect();
        for u in &plan.uses {
            if bucket.is_none() || u.role != ReadRole::Own || u.table != plan.query.table {
                self.tables
                    .entry(u.table.clone())
                    .or_default()
                    .unindexed
                    .insert(read_id);
            }
        }
        let Some(bucket) = bucket else {
            self.filings.insert(
                read_id,
                Filing {
                    table: plan.query.table.clone(),
                    uses,
                    group_name: String::new(),
                    identities: Vec::new(),
                    kept: None,
                },
            );
            return;
        };
        let group_name = {
            let index = self.tables.entry(plan.query.table.clone()).or_default();
            index.key = Some(plan.query.definition.key.clone());
            let group = index.group(&bucket.columns);
            for id in &bucket.identities {
                add_filed(&mut group.by_values, id.clone(), read_id);
            }
            group.name.clone()
        };
        self.filings.insert(
            read_id,
            Filing {
                table: plan.query.table.clone(),
                uses,
                group_name,
                identities: bucket.identities,
                kept: Some(Arc::new(HashSet::new())),
            },
        );
        self.update_kept(read_id, kept);
    }

    pub(crate) fn remove(&mut self, read_id: u64) {
        let Some(filing) = self.filings.remove(&read_id) else {
            return;
        };
        for table in &filing.uses {
            if let Some(index) = self.tables.get_mut(table) {
                index.unindexed.shift_remove(&read_id);
                if index.is_empty() {
                    self.tables.remove(table);
                }
            }
        }
        if filing.group_name.is_empty() {
            return;
        }
        if let Some(index) = self.tables.get_mut(&filing.table) {
            index.unindexed.shift_remove(&read_id);
            if let Some(group) = index.groups.get_mut(&filing.group_name) {
                for id in &filing.identities {
                    remove_filed(&mut group.by_values, id, read_id);
                }
            }
            index.drop_group_if_empty(&filing.group_name);
            if let Some(prev) = &filing.kept {
                for key in prev.iter() {
                    remove_filed(&mut index.kept, key, read_id);
                }
            }
            if index.is_empty() {
                self.tables.remove(&filing.table);
            }
        }
    }

    pub(crate) fn update_kept(&mut self, read_id: u64, kept: Option<Arc<HashSet<RowKey>>>) {
        let Some(filing) = self.filings.get_mut(&read_id) else {
            return;
        };
        if filing.group_name.is_empty() {
            return;
        }
        let unchanged = match (&filing.kept, &kept) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if unchanged {
            return;
        }
        let prev = std::mem::replace(&mut filing.kept, kept.clone());
        let Some(index) = self.tables.get_mut(&filing.table) else {
            return;
        };
        let Some(next) = kept else {
            if let Some(prev_keys) = prev {
                for key in prev_keys.iter() {
                    remove_filed(&mut index.kept, key, read_id);
                }
            }
            index.unindexed.insert(read_id);
            return;
        };
        index.unindexed.shift_remove(&read_id);
        if let Some(prev_keys) = &prev {
            for key in prev_keys.iter() {
                if !next.contains(key) {
                    remove_filed(&mut index.kept, key, read_id);
                }
            }
        }
        for key in next.iter() {
            if prev.as_ref().is_none_or(|p| !p.contains(key)) {
                add_filed(&mut index.kept, key.clone(), read_id);
            }
        }
    }

    pub(crate) fn candidates<'a>(
        &mut self,
        table: &str,
        changes: &'a [Change],
        conn: &Connection,
        into: &mut IndexMap<u64, Vec<&'a Change>>,
    ) -> Result<()> {
        let has_bulk = changes
            .iter()
            .any(|c| c.table() == table && matches!(c, Change::Bulk { .. }));
        let Some(index) = self.tables.get_mut(table) else {
            return Ok(());
        };
        if has_bulk {
            let bulk_changes: Vec<&'a Change> =
                changes.iter().filter(|c| c.table() == table).collect();
            for &read_id in &index.unindexed {
                for &change in &bulk_changes {
                    push_change(into, read_id, change);
                }
            }
            for (read_id, filing) in &self.filings {
                if filing.table == table && !filing.group_name.is_empty() {
                    for &change in &bulk_changes {
                        push_change(into, *read_id, change);
                    }
                }
            }
            return Ok(());
        }
        let table_changes: Vec<&'a Change> =
            changes.iter().filter(|c| c.table() == table).collect();
        if table_changes.is_empty() {
            return Ok(());
        }
        for &read_id in &index.unindexed {
            for &change in &table_changes {
                push_change(into, read_id, change);
            }
        }
        let Some(key_cols) = index.key.clone() else {
            return Ok(());
        };
        let lookup = index.lookup_sql(table);
        let mut after_cache: HashMap<RowKey, Option<IndexMap<String, SqlValue>>> = HashMap::new();
        for change in table_changes {
            let (kind_is_delete, key_values) = match change {
                Change::Put { key, .. } | Change::Update { key, .. } => (false, key),
                Change::Delete { key, .. } => (true, key),
                Change::Bulk { .. } => continue,
            };
            let id = RowKey::from_values(key_values);
            if let Some(filed) = index.kept.get(&id) {
                filed.extend_ids(into, change);
            }
            if kind_is_delete || index.groups.is_empty() {
                continue;
            }
            let row = if let Some(cached) = after_cache.get(&id) {
                cached.clone()
            } else {
                let fetched = if let Some(sql) = &lookup {
                    let mut stmt = conn.prepare_cached(sql)?;
                    let names: Vec<String> = stmt
                        .column_names()
                        .iter()
                        .map(|n| (*n).to_string())
                        .collect();
                    stmt.query_row(params_from_iter(key_values.iter().cloned()), |r| {
                        names
                            .iter()
                            .enumerate()
                            .map(|(i, col)| Ok((col.clone(), r.get(i)?)))
                            .collect::<rusqlite::Result<IndexMap<String, SqlValue>>>()
                    })
                    .optional()?
                } else {
                    Some(
                        key_cols
                            .iter()
                            .cloned()
                            .zip(key_values.iter().cloned())
                            .collect(),
                    )
                };
                after_cache.insert(id, fetched.clone());
                fetched
            };
            let Some(row) = row else {
                continue;
            };
            for group in index.groups.values() {
                let bucket_key = RowKey::from_row_map(&group.columns, &row)?;
                if let Some(filed) = group.by_values.get(&bucket_key) {
                    filed.extend_ids(into, change);
                }
            }
        }
        Ok(())
    }
}

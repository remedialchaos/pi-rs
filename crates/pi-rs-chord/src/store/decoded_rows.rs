//! Cached decoded rows keyed by row identity so unchanged rows preserve `Revision` (`Arc`) identity.

use super::{StoredRead, table::invalid};
use crate::{Result, context::Context, delta::Revision, json::JsonValue};
use rusqlite::types::Value as SqlValue;
use std::{
    collections::HashMap,
    hash::{Hash, Hasher},
};

#[derive(Clone, Debug)]
pub struct HashSqlValue(pub SqlValue);

fn canonical_f64_bits(value: f64) -> u64 {
    if value == 0.0 {
        0.0f64.to_bits()
    } else if value.is_nan() {
        f64::NAN.to_bits()
    } else {
        value.to_bits()
    }
}

pub(crate) fn sql_value_eq(a: &SqlValue, b: &SqlValue) -> bool {
    match (a, b) {
        (SqlValue::Null, SqlValue::Null) => true,
        (SqlValue::Integer(x), SqlValue::Integer(y)) => x == y,
        (SqlValue::Real(x), SqlValue::Real(y)) => canonical_f64_bits(*x) == canonical_f64_bits(*y),
        (SqlValue::Text(x), SqlValue::Text(y)) => x == y,
        (SqlValue::Blob(x), SqlValue::Blob(y)) => x == y,
        _ => false,
    }
}

impl PartialEq for HashSqlValue {
    fn eq(&self, other: &Self) -> bool {
        sql_value_eq(&self.0, &other.0)
    }
}

impl Eq for HashSqlValue {}

impl Hash for HashSqlValue {
    fn hash<H: Hasher>(&self, state: &mut H) {
        match &self.0 {
            SqlValue::Null => 0u8.hash(state),
            SqlValue::Integer(n) => {
                1u8.hash(state);
                n.hash(state);
            }
            SqlValue::Real(n) => {
                2u8.hash(state);
                canonical_f64_bits(*n).hash(state);
            }
            SqlValue::Text(s) => {
                3u8.hash(state);
                s.hash(state);
            }
            SqlValue::Blob(b) => {
                4u8.hash(state);
                b.hash(state);
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct RowKey(Vec<HashSqlValue>);

impl RowKey {
    pub fn from_values(values: &[SqlValue]) -> Self {
        Self(values.iter().cloned().map(HashSqlValue).collect())
    }

    pub fn from_stored(key_columns: &[String], row: &StoredRead) -> Result<Self> {
        let mut out = Vec::with_capacity(key_columns.len());
        for column in key_columns {
            let value = row
                .get(column)
                .ok_or_else(|| invalid(format!("missing key column {column}")))?;
            out.push(HashSqlValue(value.clone()));
        }
        Ok(Self(out))
    }

    pub fn from_row_map(
        key_columns: &[String],
        row: &indexmap::IndexMap<String, SqlValue>,
    ) -> Result<Self> {
        let mut out = Vec::with_capacity(key_columns.len());
        for column in key_columns {
            let value = row
                .get(column)
                .ok_or_else(|| invalid(format!("missing key column {column}")))?;
            out.push(HashSqlValue(value.clone()));
        }
        Ok(Self(out))
    }
}

#[derive(Clone)]
struct Entry {
    values: Vec<SqlValue>,
    row: Revision,
}

#[derive(Default)]
enum Cache {
    #[default]
    Empty,
    One(RowKey, Entry),
    Many(HashMap<RowKey, Entry>),
}

/// Previously decoded rows keyed by row identity so shifted windows reuse unchanged `Revision` arcs.
#[derive(Default)]
pub struct DecodedRows {
    cache: Cache,
    columns: Option<Vec<String>>,
}

impl DecodedRows {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        self.cache = Cache::Empty;
        self.columns = None;
    }

    pub fn decode(
        &mut self,
        key_columns: &[String],
        stored: &[StoredRead],
        context: &Context,
        decode: &dyn Fn(&StoredRead, &Context) -> Result<JsonValue>,
    ) -> Result<Vec<Revision>> {
        if stored.is_empty() {
            self.cache = Cache::Empty;
            return Ok(Vec::new());
        }
        if stored.len() == 1 {
            let one = &stored[0];
            let id = RowKey::from_stored(key_columns, one)?;
            let entry = self.reused(&id, one, context, decode)?;
            let row = entry.row.clone();
            self.cache = Cache::One(id, entry);
            return Ok(vec![row]);
        }
        let mut many = HashMap::with_capacity(stored.len());
        let mut rows = Vec::with_capacity(stored.len());
        for each in stored {
            let id = RowKey::from_stored(key_columns, each)?;
            let entry = self.reused(&id, each, context, decode)?;
            rows.push(entry.row.clone());
            many.insert(id, entry);
        }
        self.cache = Cache::Many(many);
        Ok(rows)
    }

    fn reused(
        &mut self,
        id: &RowKey,
        stored: &StoredRead,
        context: &Context,
        decode: &dyn Fn(&StoredRead, &Context) -> Result<JsonValue>,
    ) -> Result<Entry> {
        let existing = match &self.cache {
            Cache::Empty => None,
            Cache::One(one_id, entry) => (one_id == id).then_some(entry),
            Cache::Many(map) => map.get(id),
        };
        if let Some(entry) = existing
            && self.same_stored(entry, stored)
        {
            return Ok(entry.clone());
        }
        let row = Revision::from_json(decode(stored, context)?)?;
        let columns = self
            .columns
            .get_or_insert_with(|| stored.keys().cloned().collect());
        let mut values = Vec::with_capacity(columns.len());
        for col in columns.iter() {
            values.push(stored.get(col).cloned().unwrap_or(SqlValue::Null));
        }
        Ok(Entry { values, row })
    }

    fn same_stored(&self, entry: &Entry, stored: &StoredRead) -> bool {
        let Some(columns) = &self.columns else {
            return false;
        };
        if stored.len() != columns.len() {
            return false;
        }
        columns
            .iter()
            .zip(entry.values.iter())
            .all(|(col, prev)| stored.get(col).is_some_and(|cur| sql_value_eq(cur, prev)))
    }
}

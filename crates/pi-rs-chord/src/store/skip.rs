//! Skip test proving a commit's writes leave a live query's result unchanged.

use super::{
    Bindings, ReadPlan, ReadRange, ReadRole, TableUse, decoded_rows::RowKey, step::Change,
};
use crate::Result;
use rusqlite::{Connection, OptionalExtension, params_from_iter, types::Value as SqlValue};
use std::{collections::HashSet, sync::Arc};

const PROBES_PER_READ: usize = 8;

/// Kept keys from a read's latest result: own primary keys, paired table keys, and upper page bound.
#[derive(Clone, Debug)]
pub(crate) struct KeptRows {
    pub(crate) keys: Arc<HashSet<RowKey>>,
    pub(crate) paired: Vec<Option<HashSet<RowKey>>>,
    pub(crate) past: Option<Vec<SqlValue>>,
}

pub(crate) fn skips(
    plan: &ReadPlan,
    range: &ReadRange,
    kept: Option<&KeptRows>,
    changes: &[&Change],
    conn: &Connection,
) -> Result<bool> {
    let mut probes = PROBES_PER_READ;
    for change in changes {
        for (use_idx, table_use) in plan.uses.iter().enumerate() {
            if table_use.table != change.table() {
                continue;
            }
            if !skipped(
                plan,
                range,
                table_use,
                use_idx,
                change,
                kept,
                conn,
                &mut probes,
            )? {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

#[expect(
    clippy::too_many_arguments,
    reason = "direct skip evaluation needs plan, range, use slot, change, kept state, connection, and probe budget"
)]
fn skipped(
    plan: &ReadPlan,
    range: &ReadRange,
    table_use: &TableUse,
    use_idx: usize,
    change: &Change,
    kept: Option<&KeptRows>,
    conn: &Connection,
    probes: &mut usize,
) -> Result<bool> {
    if let Change::Update { assigned, .. } = change
        && !assigns_any(assigned, &table_use.depends)
    {
        return Ok(true);
    }
    if let Change::Bulk {
        assigned: Some(assigned),
        ..
    } = change
        && !assigns_any(assigned, &table_use.depends)
    {
        return Ok(true);
    }
    let key = match change {
        Change::Put { key, .. } | Change::Update { key, .. } | Change::Delete { key, .. } => key,
        Change::Bulk { .. } => return Ok(false),
    };
    let Some(kept) = kept else {
        return Ok(false);
    };
    if !table_use.stable {
        return Ok(false);
    }
    let fetched = if table_use.role == ReadRole::Own {
        Some(&*kept.keys)
    } else {
        kept.paired.get(use_idx).and_then(Option::as_ref)
    };
    let paired_values = values_for_paired_by(plan, table_use, key)?;
    let written_key = RowKey::from_values(&paired_values);
    if fetched.is_none_or(|set| set.contains(&written_key)) {
        return Ok(false);
    }
    if table_use.role != ReadRole::Exists {
        match change {
            Change::Delete { .. } => return Ok(true),
            Change::Update { assigned, .. } if !assigns_any(assigned, &table_use.enters) => {
                return Ok(true);
            }
            _ => {}
        }
    }
    if !table_use.keyed || *probes == 0 {
        return Ok(false);
    }
    *probes -= 1;
    let Some(pairs) = table_use.pairs.as_deref() else {
        return Ok(false);
    };
    let probed_range = ReadRange {
        after: range.after.clone(),
        through: kept.past.clone().or_else(|| range.through.clone()),
        limit: 1,
    };
    let found = probe(plan, &probed_range, pairs, &paired_values, conn)?;
    Ok(!found)
}

fn assigns_any(assigned: &[String], columns: &indexmap::IndexSet<String>) -> bool {
    assigned.iter().any(|col| columns.contains(col))
}

fn values_for_paired_by(
    plan: &ReadPlan,
    table_use: &TableUse,
    written_key: &[SqlValue],
) -> Result<Vec<SqlValue>> {
    let table_key = table_key_columns(
        &plan.bindings,
        &plan.query.table,
        &plan.query.definition.key,
        &table_use.table,
    );
    let mut values = Vec::with_capacity(table_use.paired_by.len());
    for col in &table_use.paired_by {
        let Some(pos) = table_key.iter().position(|k| k == col) else {
            return Err(super::table::invalid(
                "paired column missing from table key",
            ));
        };
        let Some(val) = written_key.get(pos) else {
            return Err(super::table::invalid(
                "written key length differs from table key",
            ));
        };
        values.push(val.clone());
    }
    Ok(values)
}

fn table_key_columns<'a>(
    bindings: &'a Bindings,
    own_table: &'a str,
    own_key: &'a [String],
    target_table: &str,
) -> &'a [String] {
    if target_table == own_table {
        return own_key;
    }
    for (_, bound) in bindings.iter() {
        if bound.table == target_table {
            return &bound.definition.key;
        }
    }
    own_key
}

fn probe(
    plan: &ReadPlan,
    range: &ReadRange,
    columns: &[String],
    values: &[SqlValue],
    conn: &Connection,
) -> Result<bool> {
    let stmt = plan.probe(range, columns, values)?;
    let mut prepared = conn.prepare_cached(&stmt.sql)?;
    let found: Option<i64> = prepared
        .query_row(params_from_iter(stmt.params), |r| r.get(0))
        .optional()?;
    Ok(found.is_some())
}

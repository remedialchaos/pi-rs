use pi_rs_chord::{
    Error, Result,
    delta::{Op, apply},
    json::JsonValue,
    sqlite::BOUND_LIMIT,
    store::{
        DocumentBase, DocumentContent as EngineContent, DocumentHistory as EngineHistory,
        DocumentRecord as EngineRecord, StoreWrite,
    },
};
use rusqlite::{Connection, params_from_iter, types::Value as SqlValue};
use serde_json::Value;

use crate::storage_types::*;

use super::{QueryConn, checked_id, number, tables::encode_indexed};

pub(super) const SCOPE_NAMESPACES: [&str; 3] = ["session", "conversation:", "task:"];

fn namespace(scope: DocumentScope) -> String {
    match scope {
        DocumentScope::Session => "session".into(),
        DocumentScope::Conversation { conversation_id } => {
            format!("conversation:{conversation_id}")
        }
        DocumentScope::Task { task_id } => format!("task:{task_id}"),
    }
}

fn point(at: DocumentPoint) -> Option<i64> {
    match at {
        DocumentPoint::Current => None,
        DocumentPoint::Seq(seq) => Some(number(seq)),
    }
}

pub(super) fn create(
    owner: &str,
    record: DocumentCreate,
    base: DocumentBase,
    seq: i64,
    retire: bool,
) -> Result<StoreWrite> {
    let history = if matches!(record.scope, DocumentScope::Conversation { .. })
        && record.history == Some(DocumentHistory::Rewindable)
    {
        EngineHistory::Rewindable
    } else {
        EngineHistory::Latest
    };
    let mut engine = EngineRecord {
        id: checked_id(record.id)?,
        owner: owner.to_owned(),
        namespace: namespace(record.scope),
        kind: encode_indexed(&record.kind)?,
        key: record.key.as_deref().map(encode_indexed).transpose()?,
        history,
        created_at: seq,
        retired_at: retire.then_some(seq),
        meta: None,
        host: None,
        revision: 1,
        version: base.version,
        fingerprint: String::new(),
    };
    engine.meta = Some(serde_json::to_string(
        &record.stamp(super::unsigned(seq)?, None),
    )?);
    Ok(StoreWrite::DocumentCreate {
        record: engine,
        base: Some(base),
    })
}

pub(super) fn base(version: u64, value: JsonObject) -> Result<DocumentBase> {
    Ok(DocumentBase {
        version: super::checked_version(version)?,
        fingerprint: String::new(),
        value: JsonValue::from_serde(Value::Object(value)),
    })
}

pub(super) fn change(content: &DocumentContent) -> Result<EngineContent> {
    Ok(match content {
        DocumentContent::Base { version, value } => {
            let base = base(*version, value.clone())?;
            EngineContent::Base {
                version: base.version,
                fingerprint: Some(base.fingerprint),
                value: base.value,
            }
        }
        DocumentContent::Delta { version, ops } => EngineContent::Delta {
            version: super::checked_version(*version)?,
            ops: ops.iter().map(Op::to_json).collect(),
        },
    })
}

pub(super) struct RevisionRow {
    pub record: DocumentRecord,
    pub latest: bool,
    pub revision: i64,
    pub version: i64,
}

fn decode_record(text: &str, retired_at: Option<i64>) -> Result<DocumentRecord> {
    let mut record: DocumentRecord = serde_json::from_str(text)?;
    record.retired_at = retired_at.map(super::unsigned).transpose()?;
    Ok(record)
}

pub(super) fn by_id(c: &impl QueryConn, owner: &str, id: i64) -> Result<Option<RevisionRow>> {
    let rows = c.query_rows(
        "SELECT meta,retired_at,history,revision,version FROM chord_documents
         WHERE id=?1 AND owner=?2 AND meta IS NOT NULL AND
         (namespace='session' OR namespace GLOB 'conversation:*' OR namespace GLOB 'task:*')",
        vec![SqlValue::Integer(id), SqlValue::Text(owner.to_owned())],
    )?;
    let Some(row) = rows.first() else {
        return Ok(None);
    };
    Ok(Some(RevisionRow {
        record: decode_record(cell_text(row, 0)?, cell_opt_int(row, 1)?)?,
        latest: cell_text(row, 2)? != "rewindable",
        revision: cell_int(row, 3)?,
        version: cell_int(row, 4)?,
    }))
}

pub(super) fn occupied(c: &impl QueryConn, id: i64) -> Result<bool> {
    let rows = c.query_rows(
        "SELECT EXISTS(SELECT 1 FROM chord_documents WHERE id=?)",
        vec![SqlValue::Integer(id)],
    )?;
    let Some(row) = rows.first() else {
        return Ok(false);
    };
    Ok(cell_int(row, 0)? != 0)
}

pub(super) fn find(
    c: &impl QueryConn,
    owner: &str,
    address: &DocumentAddress,
    at: DocumentPoint,
) -> Result<Option<DocumentRecord>> {
    let sql = match at {
        DocumentPoint::Current => {
            "SELECT meta,retired_at FROM chord_documents WHERE owner=?1 AND namespace=?2 AND kind=?3 AND key=?4 AND retired_at IS NULL AND meta IS NOT NULL"
        }
        DocumentPoint::Seq(_) => {
            "SELECT meta,retired_at FROM chord_documents WHERE owner=?1 AND namespace=?2 AND kind=?3 AND key=?4 AND created_at<=?5 AND (retired_at IS NULL OR retired_at>?5) AND meta IS NOT NULL ORDER BY created_at DESC LIMIT 1"
        }
    };
    let namespace = namespace(address.scope);
    let kind = encode_indexed(&address.kind)?;
    let key = address
        .key
        .as_deref()
        .map(encode_indexed)
        .transpose()?
        .unwrap_or_default();
    let mut params = vec![
        SqlValue::Text(owner.to_owned()),
        SqlValue::Text(namespace),
        SqlValue::Text(kind),
        SqlValue::Text(key),
    ];
    if let Some(seq) = point(at) {
        params.push(SqlValue::Integer(seq));
    }
    let rows = c.query_rows(sql, params)?;
    rows.first()
        .map(|row| decode_record(cell_text(row, 0)?, cell_opt_int(row, 1)?))
        .transpose()
}

pub(super) fn scan(
    c: &Connection,
    owner: &str,
    query: &DocumentQuery,
    after: i64,
    limit: usize,
) -> Result<Vec<DocumentRecord>> {
    let mut sql = String::from(
        "SELECT meta,retired_at FROM chord_documents WHERE owner=? AND namespace=? AND id>? AND meta IS NOT NULL",
    );
    let mut values: Vec<SqlValue> = vec![
        owner.to_owned().into(),
        namespace(query.scope).into(),
        after.into(),
    ];
    match query.at {
        DocumentPoint::Current => sql.push_str(" AND retired_at IS NULL"),
        DocumentPoint::Seq(seq) => {
            sql.push_str(" AND created_at<=? AND (retired_at IS NULL OR retired_at>?)");
            let seq = number(seq);
            values.push(seq.into());
            values.push(seq.into());
        }
    }
    if let Some(kind) = query.kind.as_deref() {
        sql.push_str(" AND kind=?");
        values.push(encode_indexed(kind)?.into());
    }
    sql.push_str(" ORDER BY id ASC ");
    sql.push_str(BOUND_LIMIT);
    values.push(i64::try_from(limit).unwrap_or(i64::MAX).into());
    let mut statement = c.prepare_cached(&sql)?;
    let mut rows = statement.query(params_from_iter(values))?;
    let mut records = Vec::new();
    while let Some(row) = rows.next()? {
        records.push(decode_record(text(row, 0)?, row.get(1)?)?);
    }
    Ok(records)
}

pub(super) fn load(
    c: &impl QueryConn,
    owner: &str,
    id: i64,
    at: DocumentPoint,
) -> Result<Option<StoredDocument>> {
    let Some(found) = by_id(c, owner, id)? else {
        return Ok(None);
    };
    if at != DocumentPoint::Current && found.latest {
        return Err(Error::Invalid(format!(
            "Document {id} does not retain historical content"
        )));
    }
    if !found.record.alive_at(at) {
        return Ok(None);
    }
    let seq = point(at).unwrap_or(i64::MAX);
    let rows = c.query_rows(
        "SELECT kind,version,content FROM chord_revisions WHERE document_id=?1 AND seq<=?2 AND seq>=(
           SELECT max(seq) FROM chord_revisions WHERE document_id=?1 AND kind='base' AND seq<=?2
         ) ORDER BY seq",
        vec![SqlValue::Integer(id), SqlValue::Integer(seq)],
    )?;
    let missing_base = || {
        Error::Invalid(format!(
            "Document {id} has no stored base at the requested point"
        ))
    };
    let mut iter = rows.iter();
    let first = iter.next().ok_or_else(missing_base)?;
    if cell_text(first, 0)? != "base" {
        return Err(missing_base());
    }
    let version = cell_int(first, 1)?;
    let mut value: JsonValue = serde_json::from_str(cell_text(first, 2)?)?;
    let mut deltas_since_base = 0;
    for row in iter {
        if cell_text(row, 0)? != "delta" || cell_int(row, 1)? != version {
            return Err(Error::Invalid(format!(
                "Document {id} has incompatible revisions"
            )));
        }
        let wire: Vec<JsonValue> = serde_json::from_str(cell_text(row, 2)?)?;
        let ops = wire
            .iter()
            .map(Op::from_json)
            .collect::<std::result::Result<Vec<_>, _>>()?;
        value = apply(value, &ops)?;
        deltas_since_base += 1;
    }
    let Value::Object(value) = value.to_serde()? else {
        return Err(Error::Invalid(format!(
            "Document {id} content is not a JSON object"
        )));
    };
    Ok(Some(StoredDocument {
        record: found.record,
        version: super::unsigned(version)?,
        value,
        deltas_since_base,
    }))
}

fn text<'a>(row: &'a rusqlite::Row<'_>, column: usize) -> Result<&'a str> {
    Ok(row
        .get_ref(column)?
        .as_str()
        .map_err(rusqlite::Error::from)?)
}

fn cell_text(row: &[SqlValue], column: usize) -> Result<&str> {
    match row.get(column) {
        Some(SqlValue::Text(text)) => Ok(text.as_str()),
        _ => Err(Error::Invalid("Expected SQLite text column".into())),
    }
}

fn cell_int(row: &[SqlValue], column: usize) -> Result<i64> {
    match row.get(column) {
        Some(SqlValue::Integer(value)) => Ok(*value),
        _ => Err(Error::Invalid("Expected SQLite integer column".into())),
    }
}

fn cell_opt_int(row: &[SqlValue], column: usize) -> Result<Option<i64>> {
    match row.get(column) {
        Some(SqlValue::Null) => Ok(None),
        Some(SqlValue::Integer(value)) => Ok(Some(*value)),
        _ => Err(Error::Invalid(
            "Expected nullable SQLite integer column".into(),
        )),
    }
}

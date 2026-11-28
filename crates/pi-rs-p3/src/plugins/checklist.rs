//! The `checklist` plugin: checklist items (`checklist.checklist`) backed by SQLite.

use std::sync::{Arc, Mutex};

use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChecklistItem {
    pub id: String,
    pub text: String,
    pub done: bool,
    pub order: i64,
}

pub struct ChecklistStore {
    conn: Mutex<Connection>,
}

impl ChecklistStore {
    pub fn open_in_memory() -> Result<Arc<Self>, rusqlite::Error> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS p3_checklist_items (
                checklist_id TEXT NOT NULL,
                id TEXT NOT NULL,
                text TEXT NOT NULL,
                done INTEGER NOT NULL DEFAULT 0,
                ord INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (checklist_id, id)
            );",
        )?;
        Ok(Arc::new(Self {
            conn: Mutex::new(conn),
        }))
    }

    pub fn put_item(
        &self,
        checklist_id: &str,
        item: &ChecklistItem,
    ) -> Result<(), rusqlite::Error> {
        let conn = self
            .conn
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        conn.execute(
            "INSERT OR REPLACE INTO p3_checklist_items (checklist_id, id, text, done, ord)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                checklist_id,
                item.id,
                item.text,
                i32::from(item.done),
                item.order
            ],
        )?;
        Ok(())
    }

    pub fn items(&self, checklist_id: &str) -> Vec<ChecklistItem> {
        let conn = self
            .conn
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Ok(mut stmt) = conn.prepare(
            "SELECT id, text, done, ord FROM p3_checklist_items WHERE checklist_id = ?1 ORDER BY ord ASC",
        ) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map(params![checklist_id], |r| {
            Ok(ChecklistItem {
                id: r.get(0)?,
                text: r.get(1)?,
                done: r.get::<_, i32>(2)? != 0,
                order: r.get(3)?,
            })
        }) else {
            return Vec::new();
        };
        rows.filter_map(Result::ok).collect()
    }
}

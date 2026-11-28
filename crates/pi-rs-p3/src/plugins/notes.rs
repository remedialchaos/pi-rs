//! The `notes` plugin: markdown notes (`notes.note`) backed by SQLite.

use std::sync::{Arc, Mutex};

use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Note {
    pub id: String,
    pub title: String,
    pub body: String,
    pub revision: u64,
}

pub struct NotesStore {
    conn: Mutex<Connection>,
}

impl NotesStore {
    pub fn open_in_memory() -> Result<Arc<Self>, rusqlite::Error> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS p3_notes (
                id TEXT PRIMARY KEY,
                title TEXT NOT NULL,
                body TEXT NOT NULL,
                revision INTEGER NOT NULL DEFAULT 1
            );",
        )?;
        Ok(Arc::new(Self {
            conn: Mutex::new(conn),
        }))
    }

    pub fn put(&self, id: &str, title: &str, body: &str) -> Result<Note, rusqlite::Error> {
        let conn = self
            .conn
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        conn.execute(
            "INSERT INTO p3_notes (id, title, body, revision) VALUES (?1, ?2, ?3, 1)
             ON CONFLICT(id) DO UPDATE SET title=?2, body=?3, revision=revision+1",
            params![id, title, body],
        )?;
        conn.query_row(
            "SELECT id, title, body, revision FROM p3_notes WHERE id = ?1",
            params![id],
            |r| {
                Ok(Note {
                    id: r.get(0)?,
                    title: r.get(1)?,
                    body: r.get(2)?,
                    revision: r.get::<_, i64>(3)? as u64,
                })
            },
        )
    }

    pub fn get(&self, id: &str) -> Option<Note> {
        let conn = self
            .conn
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        conn.query_row(
            "SELECT id, title, body, revision FROM p3_notes WHERE id = ?1",
            params![id],
            |r| {
                Ok(Note {
                    id: r.get(0)?,
                    title: r.get(1)?,
                    body: r.get(2)?,
                    revision: r.get::<_, i64>(3)? as u64,
                })
            },
        )
        .ok()
    }
}

//! SQLite-backed store for `things` and `workspaces` (`StoreEngine` / `rusqlite`).

use std::sync::{Arc, Mutex};

use indexmap::IndexMap;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::contract::{Item, Party, Source, item_key, party_key};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThingRow {
    pub id: String,
    pub kind: String,
    pub name: String,
    pub view: Option<String>,
    pub settings: Value,
    pub created_by: Source,
    pub created_at: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceRow {
    pub id: String,
    pub parent: Option<String>,
    pub shows_things: bool,
    pub shows_people: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GrantRow {
    pub workspace: String,
    /// `None` for kind-level grants (`@make:<kind>`).
    pub thing: Option<String>,
    pub party: Party,
    pub tick: String,
    pub give: bool,
}

/// Persistent `things` and `workspaces` store.
pub struct ThingsStore {
    conn: Mutex<Connection>,
}

impl ThingsStore {
    pub fn open_in_memory() -> Result<Arc<Self>, rusqlite::Error> {
        let conn = Connection::open_in_memory()?;
        Self::init(conn)
    }

    pub fn open_file(path: &std::path::Path) -> Result<Arc<Self>, rusqlite::Error> {
        let conn = Connection::open(path)?;
        Self::init(conn)
    }

    fn init(conn: Connection) -> Result<Arc<Self>, rusqlite::Error> {
        conn.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS p3_things (
                id TEXT PRIMARY KEY,
                kind TEXT NOT NULL,
                name TEXT NOT NULL,
                view TEXT,
                settings TEXT NOT NULL,
                created_by TEXT NOT NULL,
                created_at INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS p3_workspaces (
                id TEXT PRIMARY KEY,
                parent TEXT,
                shows_things INTEGER NOT NULL DEFAULT 1,
                shows_people INTEGER NOT NULL DEFAULT 1
            );
            CREATE TABLE IF NOT EXISTS p3_workspace_links (
                workspace TEXT NOT NULL,
                thing TEXT NOT NULL,
                PRIMARY KEY (workspace, thing)
            );
            CREATE TABLE IF NOT EXISTS p3_workspace_parties (
                workspace TEXT NOT NULL,
                party_key TEXT NOT NULL,
                party_json TEXT NOT NULL,
                PRIMARY KEY (workspace, party_key)
            );
            CREATE TABLE IF NOT EXISTS p3_workspace_switches (
                workspace TEXT NOT NULL,
                item_key TEXT NOT NULL,
                shown INTEGER NOT NULL,
                PRIMARY KEY (workspace, item_key)
            );
            CREATE TABLE IF NOT EXISTS p3_grants (
                workspace TEXT NOT NULL,
                thing TEXT NOT NULL,
                party_key TEXT NOT NULL,
                party_json TEXT NOT NULL,
                tick TEXT NOT NULL,
                give INTEGER NOT NULL,
                PRIMARY KEY (workspace, thing, party_key, tick)
            );
            ",
        )?;
        Ok(Arc::new(Self {
            conn: Mutex::new(conn),
        }))
    }

    pub fn put_thing(&self, row: &ThingRow) -> Result<(), rusqlite::Error> {
        let conn = self
            .conn
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let settings = serde_json::to_string(&row.settings).unwrap_or_else(|_| "null".into());
        let created_by = serde_json::to_string(&row.created_by).unwrap_or_else(|_| "{}".into());
        conn.execute(
            "INSERT INTO p3_things (id, kind, name, view, settings, created_by, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(id) DO UPDATE SET kind=?2, name=?3, view=?4, settings=?5",
            params![
                row.id,
                row.kind,
                row.name,
                row.view,
                settings,
                created_by,
                row.created_at as i64
            ],
        )?;
        Ok(())
    }

    pub fn get_thing(&self, id: &str) -> Option<ThingRow> {
        let conn = self
            .conn
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        conn.query_row(
            "SELECT id, kind, name, view, settings, created_by, created_at FROM p3_things WHERE id = ?1",
            params![id],
            |r| {
                let settings_s: String = r.get(4)?;
                let created_s: String = r.get(5)?;
                Ok(ThingRow {
                    id: r.get(0)?,
                    kind: r.get(1)?,
                    name: r.get(2)?,
                    view: r.get(3)?,
                    settings: serde_json::from_str(&settings_s).unwrap_or(Value::Null),
                    created_by: serde_json::from_str(&created_s)
                        .unwrap_or(Source::Plugin { plugin: "things".into() }),
                    created_at: r.get::<_, i64>(6)? as u64,
                })
            },
        )
        .ok()
    }

    pub fn put_workspace(&self, row: &WorkspaceRow) -> Result<(), rusqlite::Error> {
        let conn = self
            .conn
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        conn.execute(
            "INSERT INTO p3_workspaces (id, parent, shows_things, shows_people)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(id) DO UPDATE SET parent=?2, shows_things=?3, shows_people=?4",
            params![
                row.id,
                row.parent,
                i32::from(row.shows_things),
                i32::from(row.shows_people)
            ],
        )?;
        Ok(())
    }

    pub fn get_workspace(&self, id: &str) -> Option<WorkspaceRow> {
        let conn = self
            .conn
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        conn.query_row(
            "SELECT id, parent, shows_things, shows_people FROM p3_workspaces WHERE id = ?1",
            params![id],
            |r| {
                Ok(WorkspaceRow {
                    id: r.get(0)?,
                    parent: r.get(1)?,
                    shows_things: r.get::<_, i32>(2)? != 0,
                    shows_people: r.get::<_, i32>(3)? != 0,
                })
            },
        )
        .ok()
    }

    pub fn link_thing(&self, workspace: &str, thing: &str) -> Result<(), rusqlite::Error> {
        let conn = self
            .conn
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        conn.execute(
            "INSERT OR IGNORE INTO p3_workspace_links (workspace, thing) VALUES (?1, ?2)",
            params![workspace, thing],
        )?;
        Ok(())
    }

    pub fn unlink_thing(&self, workspace: &str, thing: &str) -> Result<(), rusqlite::Error> {
        let conn = self
            .conn
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        conn.execute(
            "DELETE FROM p3_workspace_links WHERE workspace = ?1 AND thing = ?2",
            params![workspace, thing],
        )?;
        Ok(())
    }

    pub fn linked_things(&self, workspace: &str) -> Vec<String> {
        let conn = self
            .conn
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Ok(mut stmt) =
            conn.prepare("SELECT thing FROM p3_workspace_links WHERE workspace = ?1")
        else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map(params![workspace], |r| r.get::<_, String>(0)) else {
            return Vec::new();
        };
        rows.filter_map(Result::ok).collect()
    }

    pub fn put_party(&self, workspace: &str, party: &Party) -> Result<(), rusqlite::Error> {
        let conn = self
            .conn
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let pk = party_key(party);
        let pj = serde_json::to_string(party).unwrap_or_else(|_| "{}".into());
        conn.execute(
            "INSERT OR REPLACE INTO p3_workspace_parties (workspace, party_key, party_json) VALUES (?1, ?2, ?3)",
            params![workspace, pk, pj],
        )?;
        Ok(())
    }

    pub fn has_party(&self, workspace: &str, party: &Party) -> bool {
        let conn = self
            .conn
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let pk = party_key(party);
        conn.query_row(
            "SELECT 1 FROM p3_workspace_parties WHERE workspace = ?1 AND party_key = ?2",
            params![workspace, pk],
            |_| Ok(()),
        )
        .is_ok()
    }

    pub fn set_switch(
        &self,
        workspace: &str,
        item: &Item,
        shown: bool,
    ) -> Result<(), rusqlite::Error> {
        let conn = self
            .conn
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        conn.execute(
            "INSERT OR REPLACE INTO p3_workspace_switches (workspace, item_key, shown) VALUES (?1, ?2, ?3)",
            params![workspace, item_key(item), i32::from(shown)],
        )?;
        Ok(())
    }

    pub fn get_switch(&self, workspace: &str, item: &Item) -> Option<bool> {
        let conn = self
            .conn
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        conn.query_row(
            "SELECT shown FROM p3_workspace_switches WHERE workspace = ?1 AND item_key = ?2",
            params![workspace, item_key(item)],
            |r| Ok(r.get::<_, i32>(0)? != 0),
        )
        .ok()
    }

    pub fn set_grant(&self, grant: &GrantRow) -> Result<(), rusqlite::Error> {
        let conn = self
            .conn
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let thing_key = grant.thing.as_deref().unwrap_or("");
        let pk = party_key(&grant.party);
        let pj = serde_json::to_string(&grant.party).unwrap_or_else(|_| "{}".into());
        conn.execute(
            "INSERT OR REPLACE INTO p3_grants (workspace, thing, party_key, party_json, tick, give)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                grant.workspace,
                thing_key,
                pk,
                pj,
                grant.tick,
                i32::from(grant.give)
            ],
        )?;
        Ok(())
    }

    pub fn grants_for(
        &self,
        workspace: &str,
        thing: Option<&str>,
    ) -> IndexMap<(String, String), bool> {
        let conn = self
            .conn
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let thing_key = thing.unwrap_or("");
        let mut out = IndexMap::new();
        let Ok(mut stmt) = conn.prepare(
            "SELECT party_key, tick, give FROM p3_grants WHERE workspace = ?1 AND thing = ?2",
        ) else {
            return out;
        };
        let Ok(rows) = stmt.query_map(params![workspace, thing_key], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i32>(2)? != 0,
            ))
        }) else {
            return out;
        };
        for row in rows.flatten() {
            out.insert((row.0, row.1), row.2);
        }
        out
    }
}

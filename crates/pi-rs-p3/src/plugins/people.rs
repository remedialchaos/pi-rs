//! The `people` plugin: persons, groups, owner admission, and invite links.

use std::sync::{Arc, Mutex};

use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};

use crate::principals::Principal;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Person {
    pub id: String,
    pub name: String,
    pub owner: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Group {
    pub id: String,
    pub app: String,
    pub name: String,
}

/// SQLite-backed store for `people` and `groups`.
pub struct PeopleStore {
    conn: Mutex<Connection>,
}

impl PeopleStore {
    pub fn open_in_memory() -> Result<Arc<Self>, rusqlite::Error> {
        Self::init(Connection::open_in_memory()?)
    }

    pub fn open_file(path: &std::path::Path) -> Result<Arc<Self>, rusqlite::Error> {
        Self::init(Connection::open(path)?)
    }

    fn init(conn: Connection) -> Result<Arc<Self>, rusqlite::Error> {
        conn.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS p3_people (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                owner INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE IF NOT EXISTS p3_groups (
                id TEXT PRIMARY KEY,
                app TEXT NOT NULL,
                name TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS p3_group_members (
                group_id TEXT NOT NULL,
                person_id TEXT NOT NULL,
                PRIMARY KEY (group_id, person_id)
            );
            ",
        )?;
        Ok(Arc::new(Self {
            conn: Mutex::new(conn),
        }))
    }

    pub fn ensure_owner(&self, id: &str, name: &str) -> Result<Person, rusqlite::Error> {
        let conn = self
            .conn
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Ok(existing) = conn.query_row(
            "SELECT id, name, owner FROM p3_people WHERE owner = 1 LIMIT 1",
            [],
            |r| {
                Ok(Person {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    owner: r.get::<_, i32>(2)? != 0,
                })
            },
        ) {
            return Ok(existing);
        }
        conn.execute(
            "INSERT INTO p3_people (id, name, owner) VALUES (?1, ?2, 1)",
            params![id, name],
        )?;
        Ok(Person {
            id: id.to_string(),
            name: name.to_string(),
            owner: true,
        })
    }

    pub fn put_person(&self, person: &Person) -> Result<(), rusqlite::Error> {
        let conn = self
            .conn
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        conn.execute(
            "INSERT OR REPLACE INTO p3_people (id, name, owner) VALUES (?1, ?2, ?3)",
            params![person.id, person.name, i32::from(person.owner)],
        )?;
        Ok(())
    }

    pub fn get_person(&self, id: &str) -> Option<Person> {
        let conn = self
            .conn
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        conn.query_row(
            "SELECT id, name, owner FROM p3_people WHERE id = ?1",
            params![id],
            |r| {
                Ok(Person {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    owner: r.get::<_, i32>(2)? != 0,
                })
            },
        )
        .ok()
    }

    pub fn remove_person(&self, id: &str) -> Result<bool, rusqlite::Error> {
        let conn = self
            .conn
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let n = conn.execute(
            "DELETE FROM p3_people WHERE id = ?1 AND owner = 0",
            params![id],
        )?;
        Ok(n > 0)
    }

    pub fn is_owner(&self, principal: &Principal) -> bool {
        match principal {
            Principal::Person { id, .. } => self.get_person(id).is_some_and(|p| p.owner),
            _ => false,
        }
    }
}

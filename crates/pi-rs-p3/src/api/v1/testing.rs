//! In-memory / tempdir test harness helpers for `p3` server + worker Chord topologies.

use pi_rs_chord::{
    sqlite::{Options as SqliteOptions, SqliteDatabase},
    store::StoreEngine,
};

/// Opens a fresh `StoreEngine` backed by an in-memory SQLite database for plugin unit tests.
pub async fn open_test_store() -> Result<StoreEngine, pi_rs_chord::Error> {
    let db = SqliteDatabase::open(":memory:", SqliteOptions::default()).await?;
    StoreEngine::open(db).await
}

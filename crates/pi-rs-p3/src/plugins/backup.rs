//! The `backup` plugin: outbox-based Chord sync (`StoreEngine::set_outbox`), handling
//! `PutBatchResult::Refused` / `UploadResult::Refused`.

use pi_rs_chord::{context::Context, store::StoreEngine};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum BackupState {
    Off,
    On,
    Paused,
    Failed { error: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionBackupRow {
    pub session: String,
    pub state: BackupState,
    pub since: u64,
}

/// Switches the session store's outbox on or off at runtime (no marker file).
pub async fn set_session_outbox(
    store: &StoreEngine,
    enabled: bool,
    context: &Context,
) -> Result<(), pi_rs_chord::Error> {
    store.set_outbox(enabled, context).await
}

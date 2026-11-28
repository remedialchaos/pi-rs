//! A session worker's process values and Chord sync layer for the backup plugin's worker facet.

pub use pi_rs_chord::sync::{
    Body, FlushOptions, FlushScheduler, MemorySyncState, PutBatchResult, SyncClient, SyncState,
    SyncStateStore, UploadResult,
};

/// Registry name for `WorkerBusy` (count of active work items keeping the worker alive).
pub const WORKER_BUSY_REGISTRY: &str = "p3.worker-busy";

/// Registry name for `WorkerRuntime` (process values served by the base).
pub const WORKER_RUNTIME_REGISTRY: &str = "p3.worker-runtime";

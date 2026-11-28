//! UI-level liveness projection for remote references during live and rebind-loading states.

use crate::{
    Result,
    host::{Held, RefState},
    remote::RemoteReference,
    state::NativeSource,
};
use std::{collections::BTreeSet, sync::Arc};

/// A remote reference, held or got: its state, granted members, and whether it last settled live.
pub trait LiveRef {
    fn ref_state(&self) -> NativeSource<RefState>;
    fn ref_granted(&self) -> Result<Arc<BTreeSet<String>>>;
    fn ref_was_live(&self) -> bool;
}

impl LiveRef for Held {
    fn ref_state(&self) -> NativeSource<RefState> {
        self.state()
    }

    fn ref_granted(&self) -> Result<Arc<BTreeSet<String>>> {
        self.granted()
    }

    fn ref_was_live(&self) -> bool {
        self.was_live()
    }
}

impl LiveRef for RemoteReference {
    fn ref_state(&self) -> NativeSource<RefState> {
        self.state()
    }

    fn ref_granted(&self) -> Result<Arc<BTreeSet<String>>> {
        Ok(self.granted())
    }

    fn ref_was_live(&self) -> bool {
        self.was_live()
    }
}

/// Returns `Some(granted)` while `r` is live, or loading after having previously settled live.
pub fn live_grant<R: LiveRef>(reference: Option<&R>) -> Option<Arc<BTreeSet<String>>> {
    let reference = reference?;
    let state = reference.ref_state().current().ok()?;
    match state {
        RefState::Live => reference.ref_granted().ok(),
        RefState::Loading if reference.ref_was_live() => reference.ref_granted().ok(),
        RefState::Loading | RefState::Failed { .. } | RefState::Ended { .. } => None,
    }
}

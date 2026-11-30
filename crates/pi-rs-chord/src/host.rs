//! Portable facet hosting, explicit references and staged atomic reloads.
use crate::{
    Error, Result,
    context::{AbortSubscription, Cancel, Context, lock},
    contracts::{Contract, ContractKind, VersionData, granted_members, is_message_data},
    data::{ChordError, FailureCause, FailureKind, same_cause, same_json_value},
    json::JsonValue,
    state::{Batch, NativeSource, Source, Subscription},
    store::StoreEngine,
    sync::SyncFuture,
};
use indexmap::IndexMap;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::sync::watch;
mod declarations;
mod host_data;
mod lifecycle;
mod reload_cycle;
mod staging;
pub use crate::jobs::{next_delay, uuid_v7};
pub use declarations::*;
pub use reload_cycle::{CycleWait, ReloadCycles};
pub use staging::StagedReload;
#[derive(Clone, Debug, PartialEq)]
pub enum RefState {
    Loading,
    Live,
    Failed {
        cause: FailureCause,
        retry_at: Option<u64>,
    },
    Ended {
        error: ChordError,
    },
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ActivityCounts {
    pub references: usize,
    pub calls: usize,
    pub jobs: usize,
    pub lingering: usize,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Presence {
    pub params: JsonValue,
    pub principal: Option<serde_json::Value>,
    pub incarnation: String,
}
#[derive(Clone)]
pub struct HostOptions {
    /// Application-defined object identity and revocation selectors for principals.
    pub principal_policy: Option<PrincipalPolicy>,
    pub principal: Option<serde_json::Value>,
    pub address: Option<JsonValue>,
    pub store: Option<StoreEngine>,
    pub close_timeout: Duration,
    pub ready_timeout: Duration,
    pub reload_drain_timeout: Duration,
    pub on_error: Arc<dyn Fn(HostError) + Send + Sync>,
}
impl Default for HostOptions {
    fn default() -> Self {
        Self {
            principal_policy: None,
            principal: None,
            address: None,
            store: None,
            close_timeout: Duration::from_secs(30),
            ready_timeout: Duration::from_secs(60),
            reload_drain_timeout: Duration::from_secs(30),
            on_error: Arc::new(|_| {}),
        }
    }
}

#[derive(Clone, Copy)]
pub struct PrincipalPolicy {
    pub key: fn(&serde_json::Value) -> Result<String>,
    pub revoked_by: fn(&serde_json::Value, &serde_json::Value) -> bool,
}
#[derive(Clone, Debug)]
pub struct HostError {
    pub kind: String,
    pub plugin: Option<String>,
    pub object: Option<String>,
    pub error: String,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginFailure {
    pub plugin: String,
    pub error: String,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReloadReport {
    pub added: Vec<String>,
    pub changed: Vec<String>,
    pub removed: Vec<String>,
    pub failed: Vec<PluginFailure>,
    pub objects: Vec<ObjectFate>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fate {
    End,
    Retry,
    Restart,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObjectFate {
    pub object: String,
    pub kind: Fate,
}
type FacetSetup = dyn Fn(&mut FacetHost) -> Result<()> + Send + Sync;
#[derive(Clone)]
pub struct Facet(Arc<FacetSetup>);
impl Facet {
    pub fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
pub fn define_facet(setup: impl Fn(&mut FacetHost) -> Result<()> + Send + Sync + 'static) -> Facet {
    Facet(Arc::new(setup))
}
#[derive(Clone)]
pub struct PluginFacet {
    pub name: String,
    pub facet: Facet,
}
impl PluginFacet {
    pub fn new(name: impl Into<String>, facet: Facet) -> Self {
        Self {
            name: name.into(),
            facet,
        }
    }
}
type Factory = Arc<
    dyn Fn(&JsonValue, Option<&serde_json::Value>, &mut ObjectSelf) -> Result<Members>
        + Send
        + Sync,
>;
pub type Admit = Arc<
    dyn Fn(&JsonValue, &serde_json::Value) -> Result<NativeSource<Admission<JsonValue>>>
        + Send
        + Sync,
>;
#[derive(Clone, Debug, PartialEq)]
pub enum Admission<T> {
    Allow {
        value: T,
        granted: BTreeSet<String>,
    },
    Deny {
        reason: String,
        message: Option<JsonValue>,
    },
}
pub fn allow<T>(value: T, granted: impl IntoIterator<Item = impl Into<String>>) -> Admission<T> {
    Admission::Allow {
        value,
        granted: granted.into_iter().map(Into::into).collect(),
    }
}
pub fn deny<T>(reason: impl Into<String>, message: Option<JsonValue>) -> Admission<T> {
    Admission::Deny {
        reason: reason.into(),
        message,
    }
}
pub(crate) fn no_grants() -> Arc<BTreeSet<String>> {
    static EMPTY: std::sync::OnceLock<Arc<BTreeSet<String>>> = std::sync::OnceLock::new();
    EMPTY.get_or_init(|| Arc::new(BTreeSet::new())).clone()
}
pub(crate) fn lacking(label: &str, member: &str, what: &str, version: &VersionData) -> ChordError {
    if version.grantable.contains(member) {
        ChordError::new("forbidden", format!("{label} has not granted \"{member}\""))
    } else {
        ChordError::invalid(
            "member",
            format!("{label} has no {what} \"{member}\""),
            None,
        )
    }
}
#[derive(Clone, Default)]
pub struct ServeOptions {
    pub accepts: crate::contracts::AcceptsTable,
    pub admit: Option<Admit>,
    pub linger: Duration,
}
#[derive(Clone)]
struct Served {
    plugin: String,
    contract: Arc<Contract>,
    factory: Factory,
    options: ServeOptions,
    provider: Arc<crate::data::args::Provider>,
    admission_fingerprint: Option<String>,
}
impl Served {
    fn binds(&self, contract: &Contract) -> bool {
        self.provider
            .binds(contract.version(), contract.fingerprint())
    }
    fn refusal(&self, version: u64) -> Option<ChordError> {
        if version == self.contract.version() {
            return None;
        }
        if !self
            .provider
            .accepted()
            .iter()
            .any(|v| v.version == version)
        {
            return Some(ChordError::new(
                "contract_mismatch",
                format!("{} v{version} is not served here", self.contract.name()),
            ));
        }
        let old = &self.contract.version_at(version).ok()?.members;
        let mappings = self.provider.accepts().get(&version)?;
        for member in old.state.keys() {
            if matches!(
                mappings.state.get(member),
                Some(crate::contracts::ValueMapping::Refuse)
            ) {
                return Some(ChordError::new(
                    "contract_mismatch",
                    format!("{} v{version} refuses \"{member}\"", self.contract.name()),
                ));
            }
        }
        for member in old.keyed.keys() {
            if matches!(
                mappings.keyed.get(member),
                Some(crate::contracts::ValueMapping::Refuse)
            ) {
                return Some(ChordError::new(
                    "contract_mismatch",
                    format!("{} v{version} refuses \"{member}\"", self.contract.name()),
                ));
            }
        }
        for member in old.events.keys() {
            if matches!(
                mappings.events.get(member),
                Some(crate::contracts::ValueMapping::Refuse)
            ) {
                return Some(ChordError::new(
                    "contract_mismatch",
                    format!("{} v{version} refuses \"{member}\"", self.contract.name()),
                ));
            }
        }
        None
    }
    fn singleton(&self) -> bool {
        self.contract.kind() == ContractKind::Local && self.contract.params().fields.is_empty()
    }
}
#[derive(Clone)]
struct Plugin {
    facet: Facet,
    http: Option<crate::node::http::RegisteredHttp>,
    types: IndexMap<String, Arc<Served>>,
    registries: IndexMap<String, RegistryDeclaration>,
    contributions: IndexMap<String, (crate::registries::Registry<JsonValue, JsonValue>, JsonValue)>,
}
struct HostState {
    loaded: bool,
    closed: bool,
    plugins: IndexMap<String, Plugin>,
    served: IndexMap<String, Arc<Served>>,
    objects: IndexMap<String, Arc<Object>>,
    registries: IndexMap<String, crate::registries::RegistryRecord<JsonValue, JsonValue>>,
    presence: IndexMap<String, NativeSource<Vec<Presence>>>,
    revoked: BTreeSet<String>,
    links: Vec<crate::remote::RemotePeer>,
}
struct HostInner {
    options: HostOptions,
    batch: Batch,
    http: crate::node::http::HttpRegistry,
    state: Mutex<HostState>,
    reload: Arc<tokio::sync::Mutex<()>>,
    host_data: Arc<tokio::sync::RwLock<()>>,
    activity: NativeSource<ActivityCounts>,
    cycles: ReloadCycles,
    incarnation: String,
    context: Context,
    cancel: Cancel,
    page_states: crate::surfaces::PageStates,
}
#[derive(Clone)]
pub struct Host(Arc<HostInner>);
#[derive(Clone)]
pub struct WeakHost(Weak<HostInner>);
impl WeakHost {
    pub fn upgrade(&self) -> Option<Host> {
        self.0.upgrade().map(Host)
    }
}
pub fn create_host(options: HostOptions) -> Result<Host> {
    if let Some(principal) = &options.principal {
        if let Some(policy) = options.principal_policy {
            (policy.key)(principal)?;
        } else {
            crate::data::principal_key(principal)?;
        }
    }
    let report = options.on_error.clone();
    let batch = options
        .store
        .as_ref()
        .map(StoreEngine::batch)
        .unwrap_or_else(|| {
            Batch::new(move |e| {
                report(HostError {
                    kind: "batch_failed".into(),
                    plugin: None,
                    object: None,
                    error: format!("{e:?}"),
                })
            })
        });
    let activity = NativeSource::new(batch.clone(), ActivityCounts::default(), |a, b| a == b);
    let http = crate::node::http::new_registry(batch.clone(), options.on_error.clone())?;
    let (context, cancel) = Context::background().with_cancel();
    Ok(Host(Arc::new(HostInner {
        options,
        batch,
        http,
        state: Mutex::new(HostState {
            loaded: false,
            closed: false,
            plugins: IndexMap::new(),
            served: IndexMap::new(),
            objects: IndexMap::new(),
            registries: IndexMap::new(),
            presence: IndexMap::new(),
            revoked: BTreeSet::new(),
            links: Vec::new(),
        }),
        reload: Arc::new(tokio::sync::Mutex::new(())),
        host_data: Arc::new(tokio::sync::RwLock::new(())),
        activity,
        cycles: ReloadCycles::default(),
        incarnation: uuid_v7()?,
        context,
        cancel,
        page_states: Default::default(),
    })))
}
struct Object {
    admission: Mutex<Option<crate::state::NativeObservation<Admission<JsonValue>>>>,
    job_store: Mutex<Option<crate::jobs::JobStore>>,
    key: String,
    contract: Arc<Contract>,
    params: JsonValue,
    principal: Option<serde_json::Value>,
    host: Weak<HostInner>,
    documents: crate::documents::Documents,
    state: Mutex<ObjectState>,
    changed: watch::Sender<u64>,
    serial: tokio::sync::Mutex<()>,
    holders: Mutex<Vec<Weak<Binding>>>,
}
#[derive(Clone)]
enum Verdict {
    Allowed {
        value: JsonValue,
        granted: Arc<BTreeSet<String>>,
    },
    Denied {
        reason: String,
        message: Option<JsonValue>,
        error: ChordError,
    },
}
impl Verdict {
    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::Allowed {
                    value: a,
                    granted: ga,
                },
                Self::Allowed {
                    value: b,
                    granted: gb,
                },
            ) => ga == gb && same_json_value(a, b, None),
            (
                Self::Denied {
                    reason: ra,
                    message: ma,
                    ..
                },
                Self::Denied {
                    reason: rb,
                    message: mb,
                    ..
                },
            ) => {
                ra == rb
                    && match (ma, mb) {
                        (None, None) => true,
                        (Some(x), Some(y)) => same_json_value(x, y, None),
                        _ => false,
                    }
            }
            _ => false,
        }
    }
}
struct ObjectState {
    served: Option<Arc<Served>>,
    phase: RefState,
    attempt: Option<Arc<Instance>>,
    old: Option<Arc<Instance>>,
    activating_cancel: Option<(
        crate::context::AbortSignal,
        Cancel,
        crate::documents::SealToken,
    )>,
    kept_contributions: Option<KeptContributions>,
    generation: u64,
    activating: bool,
    delay: Option<u64>,
    recorded: Recorded,
    holds: usize,
    linger: u64,
    granted: Arc<BTreeSet<String>>,
    allowed: bool,
    verdict: Option<Verdict>,
    admitted_value: Option<JsonValue>,
    admitted_fingerprint: Option<String>,
}
struct KeptContributions {
    owner: crate::registries::Contributor,
    tokens: Vec<crate::registries::Registry<JsonValue, JsonValue>>,
}
struct Instance {
    id: String,
    served: Arc<Served>,
    members: Members,
    granted: Arc<BTreeSet<String>>,
    admitted_value: Option<JsonValue>,
    context: Context,
    attempt_signal: crate::context::AbortSignal,
    cancel: Cancel,
    routine_signal: crate::context::AbortSignal,
    routine_cancel: Cancel,
    cancel_error: Mutex<Option<ChordError>>,
    calls: AtomicUsize,
    changed: watch::Sender<usize>,
    dependencies: Mutex<Vec<Held>>,
    jobs: Vec<crate::jobs::Job>,
    doc_attempt: crate::documents::Attempt,
    cleanups: Mutex<Vec<Cleanup>>,
    recorded: Recorded,
    opens_natives: bool,
}
type Cleanup = Box<dyn FnOnce(String) -> SyncFuture<()> + Send>;
struct HeldKey {
    proxy: Source,
    // Keep the provider source and subscription alive until the reference moves.
    pin: Option<(String, Source, Subscription)>,
}
type GrantPair = (Arc<BTreeSet<String>>, Arc<BTreeSet<String>>);
struct Binding {
    batch: Batch,
    object: Mutex<Option<Arc<Object>>>,
    contract: Arc<Contract>,
    state: NativeSource<RefState>,
    released: AtomicBool,
    decided: AtomicBool,
    was_live: AtomicBool,
    granted: Mutex<Arc<BTreeSet<String>>>,
    projection: Mutex<Option<GrantPair>>,
    waited: Mutex<Option<FailureCause>>,
    abort: Mutex<Option<AbortSubscription>>,
    caller: Caller,
    members: Mutex<IndexMap<String, Source>>,
    subscriptions: Mutex<Vec<Subscription>>,
    bound_instance: Mutex<Option<String>>,
    keys: Mutex<IndexMap<(String, String), HeldKey>>,
}
#[derive(Clone)]
pub struct Held(Arc<Binding>);
#[derive(Clone)]
pub struct Caller {
    pub principal: Option<serde_json::Value>,
    pub incarnation: String,
}
struct CallScope {
    host: Weak<HostInner>,
    held: Mutex<Vec<Held>>,
    settled: AtomicBool,
}
#[derive(Clone)]
pub struct Ctx {
    pub context: Context,
    pub principal: Option<serde_json::Value>,
    pub incarnation: String,
    scope: Arc<CallScope>,
    old_chain: Vec<String>,
}
impl Ctx {
    fn new(host: &Host, context: Context, caller: Caller, old_chain: Vec<String>) -> Self {
        Self {
            context,
            principal: caller.principal,
            incarnation: caller.incarnation,
            scope: Arc::new(CallScope {
                host: Arc::downgrade(&host.0),
                held: Mutex::new(Vec::new()),
                settled: AtomicBool::new(false),
            }),
            old_chain,
        }
    }
    pub fn get(&self, contract: Arc<Contract>, params: JsonValue) -> Result<Held> {
        if self.scope.settled.load(Ordering::Acquire) {
            return Err(released("settled", "call settled"));
        }
        let host = Host(self.scope.host.upgrade().ok_or(Error::Closed)?);
        let held = host.hold_as(
            contract,
            params,
            Caller {
                principal: self.principal.clone(),
                incarnation: self.incarnation.clone(),
            },
            &self.context,
        )?;
        lock(&self.scope.held).push(held.clone());
        Ok(held)
    }
    pub async fn call(&self, held: &Held, method: &str, args: JsonValue) -> Result<JsonValue> {
        held.call_with_chain(method, args, self).await
    }
    pub fn settle(&self) {
        if !self.scope.settled.swap(true, Ordering::AcqRel) {
            for held in std::mem::take(&mut *lock(&self.scope.held)) {
                held.release();
            }
        }
    }
}
impl Drop for CallScope {
    fn drop(&mut self) {
        for held in lock(&self.held).drain(..) {
            held.release();
        }
    }
}
impl Host {
    pub(crate) fn report(&self, error: HostError) {
        (self.0.options.on_error)(error);
    }
    pub(crate) fn keep_peer(&self, peer: crate::remote::RemotePeer) {
        let mut state = lock(&self.0.state);
        if state.closed {
            drop(state);
            peer.close();
        } else {
            state.links.push(peer);
        }
    }
    pub(crate) fn forget_peer(&self, peer: &crate::remote::RemotePeer) {
        lock(&self.0.state)
            .links
            .retain(|registered| !registered.same_peer(peer));
    }
    pub fn downgrade(&self) -> WeakHost {
        WeakHost(Arc::downgrade(&self.0))
    }
    pub(crate) fn principal_key(&self, principal: &serde_json::Value) -> Result<String> {
        match self.0.options.principal_policy {
            Some(policy) => (policy.key)(principal),
            None => crate::data::principal_key(principal),
        }
    }
    pub fn batch(&self) -> Batch {
        self.0.batch.clone()
    }
    pub fn store(&self) -> Option<&StoreEngine> {
        self.0.options.store.as_ref()
    }
    pub fn page_state<T: Clone + PartialEq + Send + 'static>(
        &self,
        key: &str,
        initial: T,
    ) -> Result<NativeSource<T>> {
        self.0.page_states.get(key, initial, self.batch())
    }
    pub fn incarnation(&self) -> &str {
        &self.0.incarnation
    }
    pub fn activity(&self) -> NativeSource<ActivityCounts> {
        self.0.activity.clone()
    }
    pub fn root(&self) -> Root {
        Root {
            host: self.clone(),
            held: Mutex::new(Vec::new()),
            closed: AtomicBool::new(false),
        }
    }
    pub fn references(&self, name: &str) -> NativeSource<Vec<Presence>> {
        let mut state = lock(&self.0.state);
        state
            .presence
            .entry(name.into())
            .or_insert_with(|| NativeSource::new(self.0.batch.clone(), Vec::new(), |a, b| a == b))
            .clone()
    }
    pub fn hold(
        &self,
        contract: Arc<Contract>,
        params: JsonValue,
        context: &Context,
    ) -> Result<Held> {
        self.hold_as(
            contract,
            params,
            Caller {
                principal: self.0.options.principal.clone(),
                incarnation: self.0.incarnation.clone(),
            },
            context,
        )
    }
    pub async fn get(
        &self,
        contract: Arc<Contract>,
        params: JsonValue,
        context: &Context,
    ) -> Result<Held> {
        let held = self.hold(contract, params, context)?;
        if let Err(error) = held.wait(context).await {
            held.release();
            return Err(error);
        }
        Ok(held)
    }
    pub fn hold_as(
        &self,
        contract: Arc<Contract>,
        params: JsonValue,
        caller: Caller,
        context: &Context,
    ) -> Result<Held> {
        self.0.batch.assert_not_computing("host.hold")?;
        let params_key = crate::contracts::check_params(contract.params(), &params, "params")?;
        let principal = if contract.kind() == ContractKind::Remote {
            Some(caller.principal.clone().ok_or_else(|| {
                ChordError::new("forbidden", "remote reference requires a principal")
            })?)
        } else {
            None
        };
        let principal_key = principal
            .as_ref()
            .map(|principal| self.principal_key(principal))
            .transpose()?
            .unwrap_or_default();
        let key =
            crate::data::join_key(&[contract.name().into(), params_key, principal_key.clone()]);
        let (object, activate) = {
            let mut state = lock(&self.0.state);
            if state.closed {
                return Err(Error::Closed);
            }
            if state.revoked.contains(&principal_key) {
                return Err(revoked().into());
            }
            let served = state.served.get(contract.name()).cloned();
            let object = state
                .objects
                .entry(key.clone())
                .or_insert_with(|| {
                    let (changed, _) = watch::channel(0);
                    let on_error = self.0.options.on_error.clone();
                    let object_key = key.clone();
                    Arc::new(Object {
                        admission: Mutex::new(None),
                        job_store: Mutex::new(None),
                        key: key.clone(),
                        contract: contract.clone(),
                        params: params.clone(),
                        principal: principal.clone(),
                        host: Arc::downgrade(&self.0),
                        documents: crate::documents::Documents::new(
                            contract.name(),
                            self.0.batch.clone(),
                            self.0
                                .options
                                .store
                                .clone()
                                .filter(|_| {
                                    contract.kind() == ContractKind::Local
                                        && contract.params().fields.is_empty()
                                })
                                .map(|s| {
                                    crate::documents::DocumentStore::from_engine(s, contract.name())
                                }),
                            move |message| {
                                if let Some(reason) = message.strip_prefix("transaction_cancelled:")
                                {
                                    on_error(HostError {
                                        kind: "transaction_cancelled".into(),
                                        plugin: None,
                                        object: Some(object_key.clone()),
                                        error: reason.trim().to_string(),
                                    });
                                } else if message == "transaction_cancelled" {
                                    on_error(HostError {
                                        kind: "transaction_cancelled".into(),
                                        plugin: None,
                                        object: Some(object_key.clone()),
                                        error: "transaction_cancelled".into(),
                                    });
                                }
                            },
                        ),
                        state: Mutex::new(ObjectState {
                            allowed: served.as_ref().is_none_or(|s| {
                                s.contract.kind() != ContractKind::Remote
                                    || s.options.admit.is_none()
                            }),
                            served,
                            phase: RefState::Loading,
                            attempt: None,
                            old: None,
                            activating_cancel: None,
                            kept_contributions: None,
                            generation: 0,
                            activating: false,
                            delay: None,
                            recorded: Recorded::default(),
                            holds: 0,
                            linger: 0,
                            granted: no_grants(),
                            verdict: None,
                            admitted_value: None,
                            admitted_fingerprint: None,
                        }),
                        changed,
                        serial: tokio::sync::Mutex::new(()),
                        holders: Mutex::new(Vec::new()),
                    })
                })
                .clone();
            (object, state.loaded)
        };
        {
            let mut state = lock(&object.state);
            state.holds += 1;
            state.linger += 1;
        }
        let (initial_phase, initial_granted) = {
            let state = lock(&object.state);
            let granted = project_grants(&contract, &state.granted);
            (object.phase_for_parts(&state, &contract, None), granted)
        };
        let initial_decided = matches!(initial_phase, RefState::Live)
            || matches!(
                &initial_phase,
                RefState::Failed { cause, .. } if cause.kind == FailureKind::Denied
            );
        let initial_was_live = matches!(initial_phase, RefState::Live);
        let initial_waited = match &initial_phase {
            RefState::Failed { cause, .. } if cause.kind == FailureKind::Waiting => {
                Some(cause.clone())
            }
            _ => None,
        };
        let held = Held(Arc::new(Binding {
            batch: self.batch(),
            state: NativeSource::new(self.0.batch.clone(), initial_phase, |a, b| a == b),
            object: Mutex::new(Some(object.clone())),
            contract,
            released: AtomicBool::new(false),
            decided: AtomicBool::new(initial_decided),
            was_live: AtomicBool::new(initial_was_live),
            granted: Mutex::new(if initial_was_live {
                initial_granted
            } else {
                no_grants()
            }),
            projection: Mutex::new(None),
            waited: Mutex::new(initial_waited),
            abort: Mutex::new(None),
            caller,
            members: Mutex::new(IndexMap::new()),
            subscriptions: Mutex::new(Vec::new()),
            bound_instance: Mutex::new(None),
            keys: Mutex::new(IndexMap::new()),
        }));
        lock(&object.holders).push(Arc::downgrade(&held.0));
        if let Some(signal) = context.abort_signal() {
            let weak = Arc::downgrade(&held.0);
            let subscription = signal.subscribe(move |_| {
                if let Some(binding) = weak.upgrade() {
                    Held(binding).release();
                }
            });
            *lock(&held.0.abort) = Some(subscription);
        }
        self.publish_presence(object.contract.name())?;
        self.publish_activity()?;
        if activate {
            self.activate(object)?;
        }
        Ok(held)
    }
    fn publish_activity(&self) -> Result<()> {
        let objects = lock(&self.0.state)
            .objects
            .values()
            .cloned()
            .collect::<Vec<_>>();
        let mut counts = ActivityCounts::default();
        for object in objects {
            let state = lock(&object.state);
            counts.references += state.holds;
            counts.lingering += usize::from(
                state.holds == 0
                    && !matches!(state.phase, RefState::Ended { .. })
                    && state.served.as_ref().is_some_and(|s| !s.singleton()),
            );
            for instance in state.attempt.iter().chain(state.old.iter()) {
                counts.calls += instance.calls.load(Ordering::Acquire);
                counts.jobs += instance
                    .jobs
                    .iter()
                    .map(|j| {
                        j.running()
                            .iter()
                            .filter(|r| r.phase != crate::jobs::Phase::Blocked)
                            .count()
                    })
                    .sum::<usize>();
            }
        }
        self.0.activity.set(counts, &Context::background())
    }
    fn publish_presence(&self, name: &str) -> Result<()> {
        let objects = lock(&self.0.state)
            .objects
            .values()
            .filter(|o| o.contract.name() == name)
            .cloned()
            .collect::<Vec<_>>();
        let mut entries = Vec::new();
        for object in objects {
            if !lock(&object.state).allowed {
                continue;
            }
            for holder in lock(&object.holders).iter().filter_map(Weak::upgrade) {
                if !holder.released.load(Ordering::Acquire) {
                    entries.push(Presence {
                        params: object.params.clone(),
                        principal: if object.contract.kind() == ContractKind::Remote {
                            holder.caller.principal.clone()
                        } else {
                            None
                        },
                        incarnation: holder.caller.incarnation.clone(),
                    });
                }
            }
        }
        self.references(name).set(entries, &Context::background())
    }
    pub fn registry(
        &self,
        token: crate::registries::Registry<JsonValue, JsonValue>,
    ) -> crate::registries::RegistryRecord<JsonValue, JsonValue> {
        let mut state = lock(&self.0.state);
        state
            .registries
            .entry(token.name.clone())
            .or_insert_with(|| {
                crate::registries::RegistryRecord::new(token, self.0.batch.clone(), |_| {})
            })
            .clone()
    }
    pub(crate) fn http_table(&self) -> Option<crate::node::http::HttpTable> {
        if lock(&self.0.state).closed {
            return None;
        }
        self.0.http.last_good()
    }
}
fn project_grants(contract: &Contract, target: &Arc<BTreeSet<String>>) -> Arc<BTreeSet<String>> {
    if target.is_empty() {
        return no_grants();
    }
    let allowed: BTreeSet<&str> = contract
        .current()
        .grants
        .iter()
        .map(String::as_str)
        .collect();
    if target.iter().all(|name| allowed.contains(name.as_str())) {
        return target.clone();
    }
    let projected: BTreeSet<String> = target
        .iter()
        .filter(|name| allowed.contains(name.as_str()))
        .cloned()
        .collect();
    if projected.is_empty() {
        no_grants()
    } else {
        Arc::new(projected)
    }
}

impl Object {
    fn old_serves(&self, state: &ObjectState, contract: &Contract) -> bool {
        state.old.as_ref().is_some_and(|old| {
            old.served.binds(contract) && old.served.refusal(contract.version()).is_none()
        })
    }
    fn phase_for_holder(&self, holder: &Binding) -> RefState {
        let state = lock(&self.state);
        self.phase_for_parts(&state, &holder.contract, Some(&holder.waited))
    }
    fn phase_for_parts(
        &self,
        state: &ObjectState,
        contract: &Contract,
        waited: Option<&Mutex<Option<FailureCause>>>,
    ) -> RefState {
        if matches!(state.phase, RefState::Ended { .. }) {
            if let Some(waited) = waited {
                *lock(waited) = None;
            }
            return state.phase.clone();
        }
        if let Some(served) = &state.served {
            let waiting_error = if !served.binds(contract) {
                Some(ChordError::new(
                    "contract_mismatch",
                    format!("{} v{} is not served", contract.name(), contract.version()),
                ))
            } else {
                let unfit_always = matches!(state.phase, RefState::Live)
                    || matches!(
                        &state.phase,
                        RefState::Failed { cause, .. } if cause.kind == FailureKind::Denied
                    );
                if unfit_always || !self.old_serves(state, contract) {
                    served.refusal(contract.version())
                } else {
                    None
                }
            };
            if let Some(error) = waiting_error {
                let cause = FailureCause {
                    kind: FailureKind::Waiting,
                    error,
                };
                let cause = if let Some(waited) = waited {
                    let mut last = lock(waited);
                    if let Some(existing) = last.as_ref()
                        && same_cause(existing, &cause)
                    {
                        existing.clone()
                    } else {
                        *last = Some(cause.clone());
                        cause
                    }
                } else {
                    cause
                };
                return RefState::Failed {
                    cause,
                    retry_at: None,
                };
            }
        }
        if let Some(waited) = waited {
            *lock(waited) = None;
        }
        state.phase.clone()
    }
    fn moved(&self) -> Result<()> {
        self.changed.send_modify(|n| *n = n.wrapping_add(1));
        let holders = lock(&self.holders)
            .iter()
            .filter_map(Weak::upgrade)
            .collect::<Vec<_>>();
        for holder in holders {
            if !holder.released.load(Ordering::Acquire) {
                let phase = self.phase_for_holder(&holder);
                match &phase {
                    RefState::Live => {
                        let (instance, target_granted) = {
                            let state = lock(&self.state);
                            (state.attempt.clone(), state.granted.clone())
                        };
                        holder.update_projection(&target_granted);
                        holder.decided.store(true, Ordering::Release);
                        holder.was_live.store(true, Ordering::Release);
                        if let Some(instance) = instance {
                            holder.forward(&instance)?;
                        }
                    }
                    RefState::Ended { error } => {
                        holder.was_live.store(false, Ordering::Release);
                        *lock(&holder.bound_instance) = None;
                        lock(&holder.subscriptions).clear();
                        let sources = lock(&holder.members).values().cloned().collect::<Vec<_>>();
                        for source in sources {
                            source.detach(error.to_string());
                        }
                    }
                    RefState::Failed { cause, .. } => {
                        holder.was_live.store(false, Ordering::Release);
                        *lock(&holder.bound_instance) = None;
                        if cause.kind == FailureKind::Denied {
                            holder.decided.store(true, Ordering::Release);
                            *lock(&holder.granted) = no_grants();
                            *lock(&holder.projection) = None;
                        }
                        lock(&holder.subscriptions).clear();
                        let sources = lock(&holder.members).values().cloned().collect::<Vec<_>>();
                        for source in sources {
                            source.fail(cause.error.to_string(), &Context::background())?;
                        }
                    }
                    RefState::Loading => {
                        *lock(&holder.bound_instance) = None;
                    }
                }
                holder.state.set(phase, &Context::background())?;
            }
        }
        Ok(())
    }
}
impl Held {
    fn inert(contract: Arc<Contract>, batch: Batch) -> Self {
        Self(Arc::new(Binding {
            batch: batch.clone(),
            object: Mutex::new(None),
            state: NativeSource::new(batch, RefState::Loading, |a, b| a == b),
            contract,
            released: AtomicBool::new(false),
            decided: AtomicBool::new(false),
            was_live: AtomicBool::new(false),
            granted: Mutex::new(no_grants()),
            projection: Mutex::new(None),
            waited: Mutex::new(None),
            abort: Mutex::new(None),
            caller: Caller {
                principal: None,
                incarnation: String::new(),
            },
            members: Mutex::new(IndexMap::new()),
            subscriptions: Mutex::new(Vec::new()),
            bound_instance: Mutex::new(None),
            keys: Mutex::new(IndexMap::new()),
        }))
    }
    pub fn state(&self) -> NativeSource<RefState> {
        self.0.state.clone()
    }
    pub fn contract(&self) -> Arc<Contract> {
        self.0.contract.clone()
    }
    pub fn was_live(&self) -> bool {
        self.0.was_live.load(Ordering::Acquire)
    }
    pub fn granted(&self) -> Result<Arc<BTreeSet<String>>> {
        if self.0.released.load(Ordering::Acquire) {
            return Err(released("ended", "reference released"));
        }
        if let Some(object) = lock(&self.0.object).clone() {
            let state = lock(&object.state);
            let denied = matches!(
                &state.phase,
                RefState::Failed { cause, .. } if cause.kind == FailureKind::Denied
            );
            if denied {
                drop(state);
                *lock(&self.0.granted) = no_grants();
                *lock(&self.0.projection) = None;
            } else if matches!(state.phase, RefState::Live) {
                let target = state.granted.clone();
                drop(state);
                self.0.update_projection(&target);
            }
        }
        Ok(lock(&self.0.granted).clone())
    }
    pub fn exposes(&self, member: &str) -> Result<bool> {
        if self.0.released.load(Ordering::Acquire) {
            return Err(released("ended", "reference released"));
        }
        if !self.0.contract.current().grantable.contains(member) {
            return Ok(true);
        }
        if !self.0.decided.load(Ordering::Acquire) {
            return Ok(true);
        }
        Ok(self.granted()?.contains(member))
    }
    pub fn release(&self) {
        if self.0.released.swap(true, Ordering::AcqRel) {
            return;
        }
        lock(&self.0.abort).take();
        let keys = std::mem::take(&mut *lock(&self.0.keys));
        for (_, key) in keys {
            key.proxy.detach("released");
        }
        lock(&self.0.subscriptions).clear();
        let members = lock(&self.0.members).values().cloned().collect::<Vec<_>>();
        for member in members {
            member.detach("released");
        }
        let object = lock(&self.0.object).take();
        let _ = self.0.state.set(
            RefState::Ended {
                error: ChordError::new("released", "reference released"),
            },
            &Context::background(),
        );
        self.0.state.detach("released");
        if let Some(object) = object {
            object.changed.send_modify(|n| *n = n.wrapping_add(1));
            let last = {
                let mut state = lock(&object.state);
                state.holds = state.holds.saturating_sub(1);
                state.holds == 0
            };
            if let Some(inner) = object.host.upgrade() {
                let host = Host(inner);
                let _ = host.publish_presence(object.contract.name());
                let _ = host.publish_activity();
                if last {
                    host.unheld(object);
                }
            }
        }
    }
    fn object(&self) -> Result<Arc<Object>> {
        if self.0.released.load(Ordering::Acquire) {
            return Err(released("ended", "reference released"));
        }
        lock(&self.0.object)
            .clone()
            .ok_or_else(|| ChordError::new("not_ready", "recording handle is inert").into())
    }
    pub async fn wait(&self, context: &Context) -> Result<()> {
        let object = self.object()?;
        let mut changed = object.changed.subscribe();
        let waiting = async {
            loop {
                changed.borrow_and_update();
                if self.0.released.load(Ordering::Acquire) {
                    return Err(released("ended", "reference released"));
                }
                match object.phase_for_holder(&self.0) {
                    RefState::Live => return Ok(()),
                    RefState::Ended { error } => return Err(error.into()),
                    RefState::Failed { cause, .. }
                        if matches!(cause.kind, FailureKind::Broken | FailureKind::Denied) =>
                    {
                        return Err(cause.error.into());
                    }
                    _ => {}
                }
                changed.changed().await.map_err(|_| Error::Closed)?;
            }
        };
        context
            .await_with(waiting)
            .await
            .map_err(|e| ChordError::new("aborted", e.to_string()))?
    }
    pub fn read(&self, name: &str) -> Result<JsonValue> {
        let source = self.member(name)?;
        Ok(source.value()?.to_json())
    }
    pub fn member(&self, name: &str) -> Result<Source> {
        if self.0.released.load(Ordering::Acquire) {
            return Err(released("ended", "reference released"));
        }
        if !self.0.contract.current_members().state.contains_key(name) {
            return Err(ChordError::invalid(
                "member",
                format!("{} has no state member \"{name}\"", self.0.contract.name()),
                None,
            )
            .into());
        }
        let object = lock(&self.0.object).clone();
        if let Some(object) = object {
            let instance = {
                let state = lock(&object.state);
                if matches!(state.phase, RefState::Live) {
                    state.attempt.clone()
                } else {
                    None
                }
            };
            if let Some(instance) = instance {
                self.0.forward(&instance)?;
            }
        }
        let proxy = lock(&self.0.members)
            .entry(name.into())
            .or_insert_with(|| Source::framed(self.0.batch.clone(), format!("held:{name}"), |_| {}))
            .clone();
        if self.0.decided.load(Ordering::Acquire)
            && self.0.contract.current().grantable.contains(name)
            && !self.granted()?.contains(name)
        {
            let error = lacking(
                self.0.contract.name(),
                name,
                "state member",
                self.0.contract.current(),
            );
            let _ = proxy.fail(error.to_string(), &Context::background());
        }
        Ok(proxy)
    }
    pub fn keyed(&self, name: &str, key: &JsonValue) -> Result<Source> {
        let object = self.object()?;
        let instance = lock(&object.state)
            .attempt
            .clone()
            .ok_or_else(|| ChordError::new("not_ready", "object is not live"))?;
        let declaration = self
            .0
            .contract
            .current_members()
            .keyed
            .get(name)
            .ok_or_else(|| {
                ChordError::invalid("keyed", format!("unknown keyed member {name}"), None)
            })?;
        let key = match (&declaration.key, key) {
            (Some(kind), key) => kind
                .key_of_address(key)?
                .ok_or_else(|| ChordError::invalid("key", "invalid keyed member address", None))?,
            (None, JsonValue::String(key)) => key.to_utf8()?,
            _ => return Err(ChordError::invalid("key", "expected a string key", None).into()),
        };
        self.0.pin_key(&instance, name, &key)
    }

    pub fn query(&self, member: &str, name: &str, args: JsonValue) -> Result<crate::store::Query> {
        let object = self.object()?;
        let instance = {
            let state = lock(&object.state);
            if matches!(state.phase, RefState::Loading)
                && !object.old_serves(&state, &self.0.contract)
            {
                return Err(ChordError::new(
                    "not_ready",
                    format!("{}: not live yet", self.0.contract.name()),
                )
                .into());
            }
            state
                .attempt
                .as_ref()
                .or(state.old.as_ref())
                .cloned()
                .ok_or_else(|| ChordError::new("not_ready", "object is not live"))?
        };
        let build = instance
            .members
            .queries
            .get(member)
            .and_then(|queries| queries.get(name))
            .ok_or_else(|| {
                ChordError::invalid("query", format!("unknown query {member}.{name}"), None)
            })?;
        let schema = &self.0.contract.current_members().queries[member].args[name];
        crate::data::Validator::compile(&schema.schema.to_serde()?)?
            .check(&args.to_serde()?, name)?;
        build(args)
    }
    pub fn subscribe_event(
        &self,
        name: &str,
        listener: impl Fn(JsonValue) + Send + Sync + 'static,
    ) -> Result<EventSubscription> {
        self.subscribe_event_at(name, move |value, _| listener(value))
    }
    pub fn subscribe_event_at(
        &self,
        name: &str,
        listener: impl Fn(JsonValue, u64) + Send + Sync + 'static,
    ) -> Result<EventSubscription> {
        let object = self.object()?;
        if !self.0.contract.current_members().events.contains_key(name) {
            return Err(
                ChordError::invalid("event", format!("unknown event member {name}"), None).into(),
            );
        }
        let state = lock(&object.state);
        let instance = state
            .attempt
            .as_ref()
            .ok_or_else(|| ChordError::new("not_ready", "object is not live"))?;
        let Some(channel) = instance.members.events.get(name) else {
            return Ok(EventChannel::default().subscribe_at(listener));
        };
        Ok(channel.subscribe_at(listener))
    }
    pub fn retry(&self) -> Result<()> {
        let object = self.object()?;
        let host = Host(object.host.upgrade().ok_or(Error::Closed)?);
        host.activate(object)
    }
}
impl Binding {
    fn update_projection(&self, target: &Arc<BTreeSet<String>>) {
        let mut cache = lock(&self.projection);
        let projected = if let Some((from, to)) = cache.as_ref()
            && Arc::ptr_eq(from, target)
        {
            to.clone()
        } else {
            let next = project_grants(&self.contract, target);
            *cache = Some((target.clone(), next.clone()));
            next
        };
        drop(cache);
        *lock(&self.granted) = projected;
    }
    fn pin_key(&self, instance: &Instance, name: &str, key: &str) -> Result<Source> {
        let slot = (name.to_owned(), key.to_owned());
        let proxy = {
            let mut keys = lock(&self.keys);
            let entry = keys.entry(slot.clone()).or_insert_with(|| HeldKey {
                proxy: Source::framed(self.batch.clone(), format!("held:{name}:{key}"), |_| {}),
                pin: None,
            });
            if entry
                .pin
                .as_ref()
                .is_some_and(|(bound, _, _)| bound == &instance.id)
            {
                return Ok(entry.proxy.clone());
            }
            entry.pin.take();
            entry.proxy.clone()
        };
        let resolve = instance.members.keyed.get(name).ok_or_else(|| {
            ChordError::invalid("keyed", format!("unknown keyed member {name}"), None)
        })?;
        let source = resolve(JsonValue::String(key.into()))?;
        let schema = &self.contract.current_members().keyed[name].snapshot.schema;
        let validator = crate::data::Validator::compile(&schema.to_serde()?)?;
        let value = source.value()?;
        validator.check(&value.to_json().to_serde()?, name)?;
        proxy.set_revision(value, &Context::background())?;
        let target = proxy.clone();
        let subscription = source.subscribe(
            move |call, context| match call {
                crate::watch::WatchCall::Value { value, .. } => target.set(value, context),
                crate::watch::WatchCall::Failed { error } => target.fail(error, context),
            },
            |_| {},
        );
        if let Some(entry) = lock(&self.keys).get_mut(&slot) {
            entry.pin = Some((instance.id.clone(), source, subscription));
        }
        Ok(proxy)
    }
    fn forward(&self, instance: &Instance) -> Result<()> {
        {
            let mut bound = lock(&self.bound_instance);
            if bound.as_deref() == Some(&instance.id) {
                return Ok(());
            }
            *bound = Some(instance.id.clone());
        }
        lock(&self.subscriptions).clear();
        let object = lock(&self.object).clone().ok_or(Error::Closed)?;
        let host = Host(object.host.upgrade().ok_or(Error::Closed)?);
        let projected = project_grants(&self.contract, &instance.granted);
        let at = instance
            .served
            .contract
            .version_at(self.contract.version())?;
        let wanted = granted_members(at, &projected);
        let mappings = instance
            .served
            .provider
            .accepts()
            .get(&self.contract.version());
        let mut subscriptions = Vec::new();
        for name in wanted.state.keys() {
            let proxy = {
                let mut members = lock(&self.members);
                members
                    .entry(name.clone())
                    .or_insert_with(|| Source::framed(host.batch(), format!("held:{name}"), |_| {}))
                    .clone()
            };
            let mapping = mappings.and_then(|m| m.state.get(name));
            match mapping {
                Some(crate::contracts::ValueMapping::Refuse) => {
                    proxy.fail(
                        ChordError::new(
                            "contract_mismatch",
                            format!(
                                "{} v{} refuses \"{name}\"",
                                self.contract.name(),
                                self.contract.version()
                            ),
                        )
                        .to_string(),
                        &Context::background(),
                    )?;
                }
                Some(crate::contracts::ValueMapping::Map(adapt)) => {
                    if let Some(source) = instance.members.state.get(name) {
                        let adapt_val = |v: &crate::delta::Revision| -> Result<JsonValue> {
                            let adapted =
                                adapt(pi_rs_schema::Value::from(&v.to_json().to_serde()?))?;
                            let json = serde_json::Value::try_from(adapted)
                                .map_err(|e| Error::Invalid(e.to_string()))?;
                            Ok(JsonValue::from_serde(json))
                        };
                        match source.value().and_then(|v| adapt_val(&v)) {
                            Ok(value) => proxy.set(value, &Context::background())?,
                            Err(error) => proxy.fail(error.to_string(), &Context::background())?,
                        }
                        let adapt = adapt.clone();
                        let proxy = proxy.clone();
                        subscriptions.push(source.subscribe(
                            move |call, context| match call {
                                crate::watch::WatchCall::Value { value, .. } => {
                                    let val = (|| -> Result<JsonValue> {
                                        let adapted =
                                            adapt(pi_rs_schema::Value::from(&value.to_serde()?))?;
                                        let json = serde_json::Value::try_from(adapted)
                                            .map_err(|e| Error::Invalid(e.to_string()))?;
                                        Ok(JsonValue::from_serde(json))
                                    })();
                                    match val {
                                        Ok(v) => proxy.set(v, context),
                                        Err(e) => proxy.fail(e.to_string(), context),
                                    }
                                }
                                crate::watch::WatchCall::Failed { error } => {
                                    proxy.fail(error, context)
                                }
                            },
                            |_| {},
                        ));
                    } else {
                        let current_granted =
                            granted_members(instance.served.contract.current(), &instance.granted);
                        let sources: Vec<(String, Source)> = current_granted
                            .state
                            .keys()
                            .filter_map(|k| {
                                instance
                                    .members
                                    .state
                                    .get(k)
                                    .map(|s| (k.clone(), s.clone()))
                            })
                            .collect();
                        let compute = {
                            let sources = sources.clone();
                            let adapt = adapt.clone();
                            move || -> Result<JsonValue> {
                                let mut map = indexmap::IndexMap::new();
                                for (k, s) in &sources {
                                    let v = s.value()?.to_json().to_serde()?;
                                    map.insert(k.clone(), pi_rs_schema::Value::from(&v));
                                }
                                let adapted = adapt(pi_rs_schema::Value::Object(map))?;
                                let json = serde_json::Value::try_from(adapted)
                                    .map_err(|e| Error::Invalid(e.to_string()))?;
                                Ok(JsonValue::from_serde(json))
                            }
                        };
                        match compute() {
                            Ok(value) => proxy.set(value, &Context::background())?,
                            Err(error) => proxy.fail(error.to_string(), &Context::background())?,
                        }
                        for (_, s) in &sources {
                            let proxy = proxy.clone();
                            let sources = sources.clone();
                            let adapt = adapt.clone();
                            subscriptions.push(s.subscribe(
                                move |call, context| match call {
                                    crate::watch::WatchCall::Value { .. } => {
                                        let res = (|| -> Result<JsonValue> {
                                            let mut map = indexmap::IndexMap::new();
                                            for (k, src) in &sources {
                                                let v = src.value()?.to_json().to_serde()?;
                                                map.insert(
                                                    k.clone(),
                                                    pi_rs_schema::Value::from(&v),
                                                );
                                            }
                                            let adapted = adapt(pi_rs_schema::Value::Object(map))?;
                                            let json = serde_json::Value::try_from(adapted)
                                                .map_err(|e| Error::Invalid(e.to_string()))?;
                                            Ok(JsonValue::from_serde(json))
                                        })();
                                        match res {
                                            Ok(v) => proxy.set(v, context),
                                            Err(e) => proxy.fail(e.to_string(), context),
                                        }
                                    }
                                    crate::watch::WatchCall::Failed { error } => {
                                        proxy.fail(error, context)
                                    }
                                },
                                |_| {},
                            ));
                        }
                    }
                }
                None => {
                    if let Some(source) = instance.members.state.get(name) {
                        match source.value() {
                            Ok(value) => proxy.set_revision(value, &Context::background())?,
                            Err(error) => proxy.fail(error.to_string(), &Context::background())?,
                        }
                        subscriptions.push(source.subscribe(
                            move |call, context| match call {
                                crate::watch::WatchCall::Value { value, .. } => {
                                    proxy.set(value, context)
                                }
                                crate::watch::WatchCall::Failed { error } => {
                                    proxy.fail(error, context)
                                }
                            },
                            |_| {},
                        ));
                    } else {
                        let error = lacking(
                            self.contract.name(),
                            name,
                            "state member",
                            instance.served.contract.current(),
                        );
                        proxy.fail(error.to_string(), &Context::background())?;
                    }
                }
            }
        }
        let existing: Vec<(String, Source)> = lock(&self.members)
            .iter()
            .filter(|(name, _)| !wanted.state.contains_key(*name))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        for (name, proxy) in existing {
            let error = lacking(self.contract.name(), &name, "state member", at);
            proxy.fail(error.to_string(), &Context::background())?;
        }
        *lock(&self.subscriptions) = subscriptions;
        let keys = lock(&self.keys)
            .iter()
            .map(|((member, key), entry)| (member.clone(), key.clone(), entry.proxy.clone()))
            .collect::<Vec<_>>();
        for (member, key, proxy) in keys {
            if let Err(error) = self.pin_key(instance, &member, &key) {
                proxy.fail(error.to_string(), &Context::background())?;
            }
        }
        Ok(())
    }
}
impl Drop for Binding {
    fn drop(&mut self) {
        if !self.released.load(Ordering::Acquire)
            && let Some(object) = lock(&self.object).take()
        {
            let last = {
                let mut state = lock(&object.state);
                state.holds = state.holds.saturating_sub(1);
                state.holds == 0
            };
            if let Some(inner) = object.host.upgrade() {
                let host = Host(inner);
                let _ = host.publish_presence(object.contract.name());
                let _ = host.publish_activity();
                if last {
                    host.unheld(object);
                }
            }
        }
    }
}
pub struct Root {
    host: Host,
    held: Mutex<Vec<Held>>,
    closed: AtomicBool,
}
impl Root {
    pub fn hold(&self, contract: Arc<Contract>, params: JsonValue) -> Result<Held> {
        if self.closed.load(Ordering::Acquire) {
            return Err(Error::Closed);
        }
        let held = self.host.hold(contract, params, &Context::background())?;
        lock(&self.held).push(held.clone());
        Ok(held)
    }
    pub fn close(&self) {
        if !self.closed.swap(true, Ordering::AcqRel) {
            for held in std::mem::take(&mut *lock(&self.held)) {
                held.release();
            }
        }
    }
}
impl Drop for Root {
    fn drop(&mut self) {
        self.close();
    }
}
fn released(reason: &str, message: &str) -> Error {
    let mut e = ChordError::new("released", message);
    e.reason = Some(reason.into());
    e.into()
}
pub(crate) fn revoked() -> ChordError {
    let mut e = ChordError::new("forbidden", "principal revoked");
    e.reason = Some("revoked".into());
    e
}
fn as_chord(error: Error) -> ChordError {
    match error {
        Error::Chord(error) => *error,
        other => ChordError::new("unavailable", other.to_string()),
    }
}

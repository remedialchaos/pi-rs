//! Owned declarations, materialized versions and edit-driven compatibility history.
use super::*;
use indexmap::IndexSet;
use std::{
    collections::{BTreeSet, HashSet},
    sync::Arc,
};

const RESERVED_MEMBERS: [&str; 5] = ["then", "release", "granted", "state", "retry"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContractKind {
    Local,
    Remote,
}
impl ContractKind {
    fn name(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Remote => "remote",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MemberKind {
    State,
    Method,
    Keyed,
    Event,
    Queries,
}
impl MemberKind {
    fn name(self) -> &'static str {
        match self {
            Self::State => "state",
            Self::Method => "method",
            Self::Keyed => "keyed",
            Self::Event => "event",
            Self::Queries => "queries",
        }
    }
}

#[derive(Clone, Debug)]
pub enum Member {
    State(JsonValue),
    Method {
        args: JsonValue,
        result: JsonValue,
    },
    Keyed {
        schema: JsonValue,
        key: Option<HostKind>,
    },
    Event(JsonValue),
    Queries {
        item: JsonValue,
        args: IndexMap<String, JsonValue>,
    },
    Grantable(Box<Member>),
}
impl Member {
    fn kind(&self) -> MemberKind {
        match self {
            Self::State(_) => MemberKind::State,
            Self::Method { .. } => MemberKind::Method,
            Self::Keyed { .. } => MemberKind::Keyed,
            Self::Event(_) => MemberKind::Event,
            Self::Queries { .. } => MemberKind::Queries,
            Self::Grantable(inner) => inner.kind(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MethodData {
    pub args: Snapshot,
    pub result: Snapshot,
}
#[derive(Clone, Debug, PartialEq)]
pub struct KeyedSnapshot {
    pub snapshot: Snapshot,
    pub key: Option<HostKind>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct QueriesData {
    pub item: Snapshot,
    pub args: IndexMap<String, Snapshot>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MembersData {
    pub state: IndexMap<String, Snapshot>,
    pub methods: IndexMap<String, MethodData>,
    pub keyed: IndexMap<String, KeyedSnapshot>,
    pub events: IndexMap<String, Snapshot>,
    pub queries: IndexMap<String, QueriesData>,
}
impl MembersData {
    fn has(&self, name: &str) -> bool {
        self.state.contains_key(name)
            || self.methods.contains_key(name)
            || self.keyed.contains_key(name)
            || self.events.contains_key(name)
            || self.queries.contains_key(name)
    }
    fn contains(&self, name: &str, kind: MemberKind) -> bool {
        match kind {
            MemberKind::State => self.state.contains_key(name),
            MemberKind::Method => self.methods.contains_key(name),
            MemberKind::Keyed => self.keyed.contains_key(name),
            MemberKind::Event => self.events.contains_key(name),
            MemberKind::Queries => self.queries.contains_key(name),
        }
    }
    fn insert(&mut self, name: &str, member: Member, path: &str) -> Result<()> {
        match member {
            Member::State(schema) => {
                self.state
                    .insert(name.into(), snapshot_schema(&schema, path)?);
            }
            Member::Method { args, result } => {
                self.methods.insert(
                    name.into(),
                    MethodData {
                        args: snapshot_arguments(&args, &format!("{path}.args"))?,
                        result: snapshot_schema(&result, &format!("{path}.result"))?,
                    },
                );
            }
            Member::Keyed { schema, key } => {
                self.keyed.insert(
                    name.into(),
                    KeyedSnapshot {
                        snapshot: snapshot_schema(&schema, path)?,
                        key,
                    },
                );
            }
            Member::Event(schema) => {
                let snapshot = snapshot_schema(&schema, path)?;
                if snapshot.bytes {
                    return Err(refused(
                        path,
                        "an event's values are JSON only (no bytes())",
                    ));
                }
                self.events.insert(name.into(), snapshot);
            }
            Member::Queries { item, args } => {
                self.queries.insert(
                    name.into(),
                    QueriesData {
                        item: snapshot_schema(&item, &format!("{path}.item"))?,
                        args: args
                            .into_iter()
                            .map(|(query, schema)| {
                                Ok((
                                    query.clone(),
                                    query_arguments(&schema, &format!("{path}.args.{query}"))?,
                                ))
                            })
                            .collect::<Result<_>>()?,
                    },
                );
            }
            Member::Grantable(_) => {
                return Err(refused(path, "nested grantable markers are not allowed"));
            }
        }
        Ok(())
    }
    fn remove(&mut self, name: &str, kind: MemberKind) -> bool {
        match kind {
            MemberKind::State => self.state.shift_remove(name).is_some(),
            MemberKind::Method => self.methods.shift_remove(name).is_some(),
            MemberKind::Keyed => self.keyed.shift_remove(name).is_some(),
            MemberKind::Event => self.events.shift_remove(name).is_some(),
            MemberKind::Queries => false,
        }
    }
}

pub fn query_arguments(schema: &JsonValue, path: &str) -> Result<Snapshot> {
    let snapshot = snapshot_arguments(schema, path)?;
    if snapshot.bytes {
        return Err(refused(
            path,
            "a query's arguments are JSON only (no bytes())",
        ));
    }
    Ok(snapshot)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ChangeSide {
    State,
    Args,
    Result,
    Keyed,
    Event,
}
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Change {
    pub member: String,
    pub side: ChangeSide,
}
#[derive(Clone, Debug)]
pub struct VersionData {
    pub version: u64,
    pub fingerprint: String,
    pub members: MembersData,
    pub grantable: IndexSet<String>,
    pub grants: Vec<String>,
    pub changes: Vec<Change>,
}
pub type HostAddress = Arc<dyn Fn(&JsonValue) -> Result<Address> + Send + Sync>;
#[derive(Clone, Debug)]
pub struct AdmissionData {
    pub schema: Snapshot,
    pub fingerprint: String,
}

#[derive(Clone)]
pub struct Contract {
    kind: ContractKind,
    name: String,
    params: ParamsData,
    host_address: Option<HostAddress>,
    flags: IndexMap<String, MessageData>,
    versions: Vec<Arc<VersionData>>,
    current: Arc<VersionData>,
    kinds: IndexMap<String, MemberKind>,
    admission: Option<AdmissionData>,
}

fn sorted_strings<'a>(items: impl IntoIterator<Item = &'a String>) -> Vec<String> {
    let mut values: Vec<String> = items.into_iter().cloned().collect();
    values.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    values
}
fn sorted_dict(entries: impl IntoIterator<Item = (String, JsonValue)>) -> JsonValue {
    let mut entries: Vec<_> = entries.into_iter().collect();
    entries.sort_by(|a, b| a.0.encode_utf16().cmp(b.0.encode_utf16()));
    object(entries.into_iter().map(|(key, value)| (key.into(), value)))
}
fn members_normal(members: &MembersData) -> JsonValue {
    sorted_dict(
        members
            .state
            .iter()
            .map(|(member, snapshot)| {
                (
                    member.clone(),
                    object([("state".into(), snapshot.normal.clone())]),
                )
            })
            .chain(members.methods.iter().map(|(member, method)| {
                (
                    member.clone(),
                    object([
                        ("args".into(), method.args.normal.clone()),
                        ("result".into(), method.result.normal.clone()),
                    ]),
                )
            }))
            .chain(members.keyed.iter().map(|(member, keyed)| {
                let mut fields = vec![("keyed".into(), keyed.snapshot.normal.clone())];
                if let Some(key) = &keyed.key {
                    fields.push(("key".into(), JsonValue::String(key.kind.as_str().into())));
                }
                (member.clone(), object(fields))
            }))
            .chain(members.events.iter().map(|(member, snapshot)| {
                (
                    member.clone(),
                    object([("event".into(), snapshot.normal.clone())]),
                )
            }))
            .chain(members.queries.iter().map(|(member, queries)| {
                (
                    member.clone(),
                    object([
                        ("queries".into(), queries.item.normal.clone()),
                        (
                            "args".into(),
                            sorted_dict(
                                queries
                                    .args
                                    .iter()
                                    .map(|(query, schema)| (query.clone(), schema.normal.clone())),
                            ),
                        ),
                    ]),
                )
            })),
    )
}

pub fn materialize(
    kind: ContractKind,
    params: &ParamsData,
    version: u64,
    members: MembersData,
    grantable: IndexSet<String>,
    flag_names: &[String],
    changes: Vec<Change>,
) -> Result<VersionData> {
    let mut normal = vec![
        ("kind".into(), JsonValue::String(kind.name().into())),
        ("params".into(), params.normal.clone()),
        ("members".into(), members_normal(&members)),
    ];
    let grants = match kind {
        ContractKind::Local => Vec::new(),
        ContractKind::Remote => {
            let sorted_grantable = sorted_strings(&grantable);
            let sorted_flags = sorted_strings(flag_names);
            normal.push((
                "grantable".into(),
                JsonValue::Array(
                    sorted_grantable
                        .iter()
                        .map(|name| JsonValue::String(name.as_str().into()))
                        .collect(),
                ),
            ));
            normal.push((
                "flags".into(),
                JsonValue::Array(
                    sorted_flags
                        .iter()
                        .map(|name| JsonValue::String(name.as_str().into()))
                        .collect(),
                ),
            ));
            let mut union = grantable
                .iter()
                .chain(flag_names.iter())
                .cloned()
                .collect::<Vec<_>>();
            union.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
            union.dedup();
            union
        }
    };
    Ok(VersionData {
        version,
        fingerprint: fingerprint_of(&object(normal))?,
        members,
        grantable,
        grants,
        changes,
    })
}

fn member_path(kind: ContractKind, base: &str, section: &str, member: &str) -> String {
    match kind {
        ContractKind::Local => format!("{base}.members.{member}"),
        ContractKind::Remote => format!("{base}.{section}.{member}"),
    }
}

fn check_members(
    kind: ContractKind,
    members: &MembersData,
    kinds: &mut IndexMap<String, MemberKind>,
    base: &str,
) -> Result<()> {
    let mut seen = HashSet::new();
    for (member_kind, section, names) in [
        (
            MemberKind::State,
            "state",
            members.state.keys().collect::<Vec<_>>(),
        ),
        (
            MemberKind::Method,
            "methods",
            members.methods.keys().collect(),
        ),
        (MemberKind::Keyed, "keyed", members.keyed.keys().collect()),
        (MemberKind::Event, "events", members.events.keys().collect()),
        (
            MemberKind::Queries,
            "queries",
            members.queries.keys().collect(),
        ),
    ] {
        for member in names {
            let path = member_path(kind, base, section, member);
            if !seen.insert(member.as_str()) {
                return Err(refused(&path, format!("\"{member}\" is declared twice")));
            }
            if RESERVED_MEMBERS.contains(&member.as_str()) {
                return Err(refused(
                    &path,
                    format!("\"{member}\" is reserved: a reference has it"),
                ));
            }
            if let Some(previous) = kinds.get(member)
                && previous != &member_kind
            {
                return Err(refused(
                    &path,
                    format!(
                        "\"{member}\" is a {} member; its kind never changes",
                        previous.name()
                    ),
                ));
            }
            kinds.insert(member.clone(), member_kind);
        }
    }
    Ok(())
}

fn unwrap_member(kind: ContractKind, member: Member, path: &str) -> Result<(Member, bool)> {
    match member {
        Member::Grantable(inner) => {
            if matches!(*inner, Member::Grantable(_)) {
                return Err(refused(path, "expected grantable(member)"));
            }
            if kind == ContractKind::Remote
                && matches!(*inner, Member::Keyed { .. } | Member::Queries { .. })
            {
                return Err(refused(
                    path,
                    "keyed and queries members are only in local contracts",
                ));
            }
            if kind == ContractKind::Local {
                return Err(refused(
                    path,
                    "only a remote contract has grantable members",
                ));
            }
            Ok((*inner, true))
        }
        other => Ok((other, false)),
    }
}

impl Contract {
    pub fn local(
        name: &str,
        version: u64,
        params: Vec<(String, JsonValue)>,
        members: IndexMap<String, Member>,
    ) -> Result<Self> {
        Self::declare(
            ContractKind::Local,
            name,
            version,
            params,
            members,
            IndexMap::new(),
            None,
        )
    }
    pub fn remote(
        name: &str,
        version: u64,
        params: Vec<(String, JsonValue)>,
        members: IndexMap<String, Member>,
        flags: IndexMap<String, MessageData>,
        host_address: HostAddress,
    ) -> Result<Self> {
        Self::declare(
            ContractKind::Remote,
            name,
            version,
            params,
            members,
            flags,
            Some(host_address),
        )
    }
    fn declare(
        kind: ContractKind,
        name: &str,
        version: u64,
        params: Vec<(String, JsonValue)>,
        declared: IndexMap<String, Member>,
        flags: IndexMap<String, MessageData>,
        host_address: Option<HostAddress>,
    ) -> Result<Self> {
        check_name(name, "A contract name")?;
        if version == 0 || version > 9_007_199_254_740_991 {
            return Err(refused(
                &format!("{name}.version"),
                "expected a positive integer",
            ));
        }
        let mut data = MembersData::default();
        let mut grantable = IndexSet::new();
        for (member, value) in declared {
            let section = match value.kind() {
                MemberKind::State => "state",
                MemberKind::Method => "methods",
                MemberKind::Keyed => "keyed",
                MemberKind::Event => "events",
                MemberKind::Queries => "queries",
            };
            let path = member_path(kind, name, section, &member);
            if kind == ContractKind::Remote
                && matches!(value, Member::Keyed { .. } | Member::Queries { .. })
            {
                return Err(refused(
                    &path,
                    "keyed and queries members are only in local contracts",
                ));
            }
            let (inner, marked) = unwrap_member(kind, value, &path)?;
            if data.has(&member) {
                return Err(refused(&path, format!("\"{member}\" is declared twice")));
            }
            if marked {
                grantable.insert(member.clone());
            }
            data.insert(&member, inner, &path)?;
        }
        if kind == ContractKind::Local && !flags.is_empty() {
            return Err(refused(
                &format!("{name}.flags"),
                "only a remote contract has flags",
            ));
        }
        for (flag, label) in &flags {
            let path = format!("{name}.flags.{flag}");
            if RESERVED_MEMBERS.contains(&flag.as_str()) {
                return Err(refused(
                    &path,
                    format!("\"{flag}\" is reserved: a reference has it"),
                ));
            }
            if data.has(flag) {
                return Err(refused(
                    &path,
                    format!("\"{flag}\" is a member: a name is a member or a flag"),
                ));
            }
            let json = label.to_json_value().map_err(|_| {
                refused(
                    &path,
                    "expected its label as a message ({ namespace, key, params })",
                )
            })?;
            if !is_message_data(&json) {
                return Err(refused(
                    &path,
                    "expected its label as a message ({ namespace, key, params })",
                ));
            }
        }
        let params = read_params(&params, &format!("{name}.params"))?;
        let mut kinds = IndexMap::new();
        check_members(kind, &data, &mut kinds, name)?;
        let flag_names: Vec<String> = flags.keys().cloned().collect();
        let current = Arc::new(materialize(
            kind,
            &params,
            version,
            data,
            grantable,
            &flag_names,
            Vec::new(),
        )?);
        Ok(Self {
            kind,
            name: name.into(),
            params,
            host_address,
            flags,
            versions: vec![current.clone()],
            current,
            kinds,
            admission: None,
        })
    }
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn kind(&self) -> ContractKind {
        self.kind
    }
    pub fn version(&self) -> u64 {
        self.current.version
    }
    pub fn fingerprint(&self) -> &str {
        &self.current.fingerprint
    }
    pub fn current(&self) -> &VersionData {
        &self.current
    }
    pub fn current_members(&self) -> &MembersData {
        &self.current.members
    }
    pub fn versions(&self) -> &[Arc<VersionData>] {
        &self.versions
    }
    pub fn params(&self) -> &ParamsData {
        &self.params
    }
    pub fn flags(&self) -> &IndexMap<String, MessageData> {
        &self.flags
    }
    pub fn admission(&self) -> Option<&AdmissionData> {
        self.admission.as_ref()
    }
    /// Admission is a separate boundary and does not participate in the contract's wire fingerprint.
    pub fn with_admission(mut self, schema: JsonValue) -> Result<Self> {
        if self.kind != ContractKind::Remote {
            return Err(refused(
                &format!("{}.admission", self.name()),
                "only a remote contract has an admission",
            ));
        }
        self.admission = Some(admission_data(
            schema,
            &format!("{}.admission", self.name()),
        )?);
        Ok(self)
    }
    pub fn host_address(&self, params: &JsonValue) -> Result<Address> {
        let host = self
            .host_address
            .as_ref()
            .ok_or_else(|| refused(self.name(), "a local contract has no host address"))?;
        check_params(&self.params, params, "params")?;
        host(params)
    }
    pub fn version_at(&self, version: u64) -> Result<&VersionData> {
        self.versions
            .iter()
            .find(|v| v.version == version)
            .map(Arc::as_ref)
            .ok_or_else(|| refused(self.name(), "unknown version"))
    }
    pub fn member_names(&self) -> MemberNames {
        let members = &self.current.members;
        MemberNames {
            state: members.state.keys().cloned().collect(),
            methods: members.methods.keys().cloned().collect(),
            events: members.events.keys().cloned().collect(),
        }
    }
    pub fn evolve(&self, edit: impl FnOnce(&mut Editor) -> Result<()>) -> Result<Self> {
        let mut editor = Editor {
            base: self.clone(),
            members: self.current.members.clone(),
            grantable: self.current.grantable.clone(),
            kinds: self.kinds.clone(),
            changes: Vec::new(),
            admission: self.admission.clone(),
        };
        edit(&mut editor)?;
        let version = self
            .version()
            .checked_add(1)
            .filter(|v| *v <= 9_007_199_254_740_991)
            .ok_or_else(|| refused(self.name(), "version overflow"))?;
        let flag_names: Vec<String> = self.flags.keys().cloned().collect();
        let current = Arc::new(materialize(
            self.kind,
            &self.params,
            version,
            editor.members,
            editor.grantable,
            &flag_names,
            editor.changes,
        )?);
        let mut next = self.clone();
        next.versions.push(current.clone());
        next.current = current;
        next.kinds = editor.kinds;
        next.admission = editor.admission;
        Ok(next)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemberNames {
    pub state: Vec<String>,
    pub methods: Vec<String>,
    pub events: Vec<String>,
}

pub fn member_order(members: &MembersData) -> MemberNames {
    let mut names = MemberNames {
        state: members.state.keys().cloned().collect(),
        methods: members.methods.keys().cloned().collect(),
        events: members.events.keys().cloned().collect(),
    };
    for list in [&mut names.state, &mut names.methods, &mut names.events] {
        list.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    }
    names
}

pub fn granted_members(version: &VersionData, granted: &BTreeSet<String>) -> MembersData {
    if version.grantable.is_empty() {
        return version.members.clone();
    }
    let allowed = |name: &str| !version.grantable.contains(name) || granted.contains(name);
    MembersData {
        state: version
            .members
            .state
            .iter()
            .filter(|(name, _)| allowed(name))
            .map(|(name, s)| (name.clone(), s.clone()))
            .collect(),
        methods: version
            .members
            .methods
            .iter()
            .filter(|(name, _)| allowed(name))
            .map(|(name, m)| (name.clone(), m.clone()))
            .collect(),
        keyed: version.members.keyed.clone(),
        events: version
            .members
            .events
            .iter()
            .filter(|(name, _)| allowed(name))
            .map(|(name, s)| (name.clone(), s.clone()))
            .collect(),
        queries: version.members.queries.clone(),
    }
}

pub fn grant_indexes(version: &VersionData, granted: &BTreeSet<String>) -> Vec<u64> {
    if granted.is_empty() || version.grants.is_empty() {
        return Vec::new();
    }
    version
        .grants
        .iter()
        .enumerate()
        .filter_map(|(index, name)| granted.contains(name).then_some(index as u64))
        .collect()
}

pub fn takes_no_args(method: &MethodData) -> bool {
    matches!(&method.args.normal,JsonValue::Object(map) if map.len()==1 && method.args.normal.get("type")==Some(&JsonValue::String("null".into())))
}

pub struct Editor {
    base: Contract,
    members: MembersData,
    grantable: IndexSet<String>,
    kinds: IndexMap<String, MemberKind>,
    changes: Vec<Change>,
    admission: Option<AdmissionData>,
}
impl Editor {
    pub fn put(&mut self, member: &str, value: Member, add: bool) -> Result<&mut Self> {
        let kind = value.kind();
        if self.base.kind == ContractKind::Remote
            && matches!(kind, MemberKind::Keyed | MemberKind::Queries)
        {
            return Err(refused(member, "only in local contracts"));
        }
        if kind == MemberKind::Queries {
            return Err(refused(member, "queries members have no evolution edits"));
        }
        let mut members = self.members.clone();
        let mut grantable = self.grantable.clone();
        let inner = if add {
            if members.has(member) || self.base.flags.contains_key(member) {
                return Err(refused(member, "already declared"));
            }
            let (inner, marked) = unwrap_member(self.base.kind, value, member)?;
            let known = self.base.kinds.get(member) == Some(&kind);
            if known
                && marked
                    != self
                        .base
                        .versions
                        .iter()
                        .any(|v| v.grantable.contains(member))
            {
                return Err(refused(
                    member,
                    "whether it is grantable never changes across a history",
                ));
            }
            if marked {
                grantable.insert(member.into());
            }
            inner
        } else {
            if matches!(value, Member::Grantable(_)) {
                return Err(refused(
                    member,
                    "grantability is fixed when the member is first declared",
                ));
            }
            if !members.contains(member, kind) {
                return Err(refused(member, format!("no such {} member", kind.name())));
            }
            value
        };
        members.insert(member, inner, member)?;
        let mut kinds = self.kinds.clone();
        check_members(self.base.kind, &members, &mut kinds, self.base.name())?;
        let sides: &[_] = match kind {
            MemberKind::State => &[ChangeSide::State],
            MemberKind::Method => &[ChangeSide::Args, ChangeSide::Result],
            MemberKind::Keyed => &[ChangeSide::Keyed],
            MemberKind::Event => &[ChangeSide::Event],
            MemberKind::Queries => {
                return Err(refused(member, "queries members have no evolution edits"));
            }
        };
        for side in sides {
            self.changes.push(Change {
                member: member.into(),
                side: *side,
            });
        }
        self.members = members;
        self.grantable = grantable;
        self.kinds = kinds;
        Ok(self)
    }
    pub fn remove(&mut self, member: &str, kind: MemberKind) -> Result<&mut Self> {
        if kind == MemberKind::Queries {
            return Err(refused(member, "queries members have no evolution edits"));
        }
        if !self.members.remove(member, kind) {
            return Err(refused(member, format!("no such {} member", kind.name())));
        }
        self.grantable.shift_remove(member);
        Ok(self)
    }
    pub fn remove_method(&mut self, member: &str) -> Result<&mut Self> {
        if self.members.methods.shift_remove(member).is_none() {
            return Err(refused(member, "no method"));
        }
        self.grantable.shift_remove(member);
        Ok(self)
    }
    pub fn method_args(&mut self, member: &str, args: JsonValue) -> Result<&mut Self> {
        self.method_sides(member, Some(args), None)
    }
    pub fn method_result(&mut self, member: &str, result: JsonValue) -> Result<&mut Self> {
        self.method_sides(member, None, Some(result))
    }
    pub fn method(
        &mut self,
        member: &str,
        args: JsonValue,
        result: JsonValue,
    ) -> Result<&mut Self> {
        self.method_sides(member, Some(args), Some(result))
    }
    fn method_sides(
        &mut self,
        member: &str,
        args: Option<JsonValue>,
        result: Option<JsonValue>,
    ) -> Result<&mut Self> {
        let args = args
            .as_ref()
            .map(|s| snapshot_arguments(s, &format!("{member}.args")))
            .transpose()?;
        let result = result
            .as_ref()
            .map(|s| snapshot_schema(s, &format!("{member}.result")))
            .transpose()?;
        let Some(method) = self.members.methods.get_mut(member) else {
            return Err(refused(member, "no method"));
        };
        if let Some(args) = args {
            method.args = args;
            self.changes.push(Change {
                member: member.into(),
                side: ChangeSide::Args,
            });
        }
        if let Some(result) = result {
            method.result = result;
            self.changes.push(Change {
                member: member.into(),
                side: ChangeSide::Result,
            });
        }
        Ok(self)
    }
    pub fn admission(&mut self, schema: JsonValue) -> Result<&mut Self> {
        if self.base.kind != ContractKind::Remote {
            return Err(refused(
                &format!("{}.admission", self.base.name()),
                "only a remote contract has an admission",
            ));
        }
        self.admission = Some(admission_data(
            schema,
            &format!("{}.admission", self.base.name()),
        )?);
        Ok(self)
    }
}

pub fn admission_data(schema: JsonValue, path: &str) -> Result<AdmissionData> {
    let schema = snapshot_schema(&schema, path)?;
    if schema.bytes {
        return Err(refused(
            path,
            "an admission's value is JSON only (no bytes())",
        ));
    }
    if schema.normal.get("type") != Some(&JsonValue::String("object".into())) {
        return Err(refused(path, "an admission's data is an obj(...)"));
    }
    if let Some(JsonValue::Object(props)) = schema.normal.get("properties")
        && props.contains_key(&JsonString::from("granted"))
    {
        return Err(refused(
            path,
            "\"granted\" is Chord's: the admitted data has no field of that name",
        ));
    }
    let fingerprint = fingerprint_of(&schema.normal)?;
    Ok(AdmissionData {
        schema,
        fingerprint,
    })
}

pub type ValueAdapter =
    Arc<dyn Fn(pi_rs_schema::Value) -> Result<pi_rs_schema::Value> + Send + Sync>;
pub type CallReplacement = Arc<
    dyn Fn(
            pi_rs_schema::Value,
            crate::context::Context,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<pi_rs_schema::Value>> + Send>,
        > + Send
        + Sync,
>;
#[derive(Clone)]
pub enum ValueMapping {
    Map(ValueAdapter),
    Refuse,
}
#[derive(Clone)]
pub enum MethodMapping {
    Refuse,
    Call(CallReplacement),
    Adapt {
        args: Option<ValueAdapter>,
        result: Option<ValueAdapter>,
    },
}
#[derive(Clone, Default)]
pub struct VersionMappings {
    pub state: IndexMap<String, ValueMapping>,
    pub methods: IndexMap<String, MethodMapping>,
    pub keyed: IndexMap<String, ValueMapping>,
    pub events: IndexMap<String, ValueMapping>,
}
pub type AcceptsTable = IndexMap<u64, VersionMappings>;
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AcceptedVersion {
    pub version: u64,
    pub fingerprint: String,
}
#[derive(Clone, Copy)]
enum Need {
    Changed,
    Removed,
    Rekeyed,
}
fn check_value_mapping(mapping: &ValueMapping, need: Need, state: bool, path: &str) -> Result<()> {
    match (mapping, need) {
        (ValueMapping::Map(_), Need::Changed | Need::Removed) if state => Ok(()),
        (ValueMapping::Map(_), Need::Changed) => Ok(()),
        (ValueMapping::Refuse, Need::Changed) if state => Err(refused(path, "expected a function")),
        (ValueMapping::Refuse, _) => Ok(()),
        _ => Err(refused(
            path,
            "expected refusal (the key kind changed or member was removed)",
        )),
    }
}
pub fn check_accepts(contract: &Contract, accepts: &AcceptsTable) -> Result<Vec<AcceptedVersion>> {
    let mut accepted = Vec::new();
    for (version, mappings) in accepts {
        let path = format!("{} accepts[{version}]", contract.name());
        let index = contract
            .versions
            .iter()
            .position(|v| v.version == *version)
            .filter(|index| *index + 1 < contract.versions.len())
            .ok_or_else(|| refused(&path, "not an older version"))?;
        let old = &contract.versions[index];
        let before = &old.members;
        let now = &contract.current().members;
        let changes: HashSet<_> = contract.versions[index + 1..]
            .iter()
            .flat_map(|v| v.changes.iter().cloned())
            .collect();
        let changed = |member: &str, side| {
            changes.contains(&Change {
                member: member.into(),
                side,
            })
        };
        let mut states = IndexMap::new();
        let mut events = IndexMap::new();
        let mut keyed = IndexMap::new();
        let mut methods: IndexMap<String, (bool, bool, bool)> = IndexMap::new();
        for member in before.state.keys() {
            let need = if !now.state.contains_key(member) {
                Some(Need::Removed)
            } else if changed(member, ChangeSide::State) {
                Some(Need::Changed)
            } else {
                None
            };
            if let Some(need) = need {
                states.insert(member.clone(), need);
            }
        }
        for member in before.events.keys() {
            if now.events.contains_key(member) && changed(member, ChangeSide::Event) {
                events.insert(member.clone(), Need::Changed);
            }
        }
        for (member, before_keyed) in &before.keyed {
            let need = match now.keyed.get(member) {
                None => Some(Need::Removed),
                Some(now_keyed)
                    if before_keyed.key.as_ref().map(|k| &k.kind)
                        != now_keyed.key.as_ref().map(|k| &k.kind) =>
                {
                    Some(Need::Rekeyed)
                }
                _ if changed(member, ChangeSide::Keyed) => Some(Need::Changed),
                _ => None,
            };
            if let Some(need) = need {
                keyed.insert(member.clone(), need);
            }
        }
        for member in before.methods.keys() {
            let need = methods.entry(member.clone()).or_default();
            need.0 |= !now.methods.contains_key(member);
            need.1 |= changed(member, ChangeSide::Args);
            need.2 |= changed(member, ChangeSide::Result);
        }
        methods.retain(|_, (removed, args, result)| *removed || *args || *result);
        for (section, needed, provided, is_state) in [
            ("state", &states, &mappings.state, true),
            ("events", &events, &mappings.events, false),
        ] {
            for key in provided.keys() {
                if !needed.contains_key(key) {
                    return Err(refused(
                        &format!("{path}.{section}.{key}"),
                        "unnecessary mapping",
                    ));
                }
            }
            for (key, need) in needed {
                let at = format!("{path}.{section}.{key}");
                let mapping = provided
                    .get(key)
                    .ok_or_else(|| refused(&at, "missing mapping"))?;
                check_value_mapping(mapping, *need, is_state, &at)?;
            }
        }
        for key in mappings.keyed.keys() {
            if !keyed.contains_key(key) {
                return Err(refused(
                    &format!("{path}.keyed.{key}"),
                    "unnecessary mapping",
                ));
            }
        }
        for (member, need) in &keyed {
            let at = format!("{path}.keyed.{member}");
            let mapping = mappings
                .keyed
                .get(member)
                .ok_or_else(|| refused(&at, "missing mapping"))?;
            check_value_mapping(mapping, *need, false, &at)?;
        }
        for member in mappings.methods.keys() {
            if !methods.contains_key(member) {
                return Err(refused(
                    &format!("{path}.methods.{member}"),
                    "unnecessary mapping",
                ));
            }
        }
        for (member, (removed, args, result)) in methods {
            let at = format!("{path}.methods.{member}");
            let mapping = mappings
                .methods
                .get(&member)
                .ok_or_else(|| refused(&at, "missing mapping"))?;
            match mapping {
                MethodMapping::Refuse | MethodMapping::Call(_) => {}
                MethodMapping::Adapt {
                    args: arg_map,
                    result: result_map,
                } => {
                    if removed {
                        return Err(refused(&at, "expected { call } or \"refuse\""));
                    }
                    for (side, needed, present) in [
                        ("args", args, arg_map.is_some()),
                        ("result", result, result_map.is_some()),
                    ] {
                        if needed != present {
                            return Err(refused(
                                &format!("{at}.{side}"),
                                if needed {
                                    "missing mapping"
                                } else {
                                    "unnecessary mapping"
                                },
                            ));
                        }
                    }
                }
            }
        }
        accepted.push(AcceptedVersion {
            version: *version,
            fingerprint: old.fingerprint.clone(),
        });
    }
    Ok(accepted)
}

//! Shared p2 plugin wire declarations, recorded from upstream Chord's contractData.
//! Schema indexes are local to each declaration. Chord snapshots and fingerprints
//! each version as it is built, including edits that leave the wire shape identical.

use indexmap::IndexMap;
use pi_rs_chord::{
    Error, Result,
    contracts::{Contract, HostKind, Member, MemberKind, MessageData, read_params, schema},
    json::JsonValue,
};
use serde::Deserialize;
use serde_json::Value;
use std::sync::Arc;

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Route {
    Server,
    Session,
}
impl Route {
    fn host(&self) -> Result<HostKind> {
        let (name, params) = match self {
            Self::Server => ("server", vec![]),
            Self::Session => ("session", vec![("id".into(), schema::str())]),
        };
        HostKind::new(name, read_params(&params, name)?)
    }
}
#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum WireMember {
    State(usize),
    Event(usize),
    Method(usize, usize),
    Keyed(usize, Option<Route>),
    Queries(usize, Vec<(String, usize)>),
}
type Members = Vec<(String, WireMember)>;
#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum RemovedKind {
    State,
    Methods,
}
#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Edit {
    Put(String, WireMember, bool),
    Remove(String, RemovedKind),
    Args(String, usize),
    Result(String, usize),
    Method(String, usize, usize),
}
#[derive(Deserialize)]
struct Declaration {
    version: u64,
    params: Vec<(String, usize)>,
    route: Option<Route>,
    members: Members,
    #[serde(default)]
    grantable: Vec<String>,
    #[serde(default)]
    flags: Vec<(String, MessageData)>,
    history: Vec<Vec<Edit>>,
    admission: Option<usize>,
    schemas: Vec<Value>,
}
include!(concat!(env!("OUT_DIR"), "/p2_contract_index.rs"));

/// Builds the named declaration and its upstream compatibility history.
pub fn lookup(name: &str) -> Result<Contract> {
    let source = declaration_source(name)
        .ok_or_else(|| Error::Invalid(format!("unknown p2 contract: {name}")))?;
    let declaration: Declaration =
        serde_json::from_str(source).map_err(|e| Error::Invalid(format!("{name}: {e}")))?;
    let schema = |i: usize| {
        declaration
            .schemas
            .get(i)
            .cloned()
            .map(JsonValue::from_serde)
            .ok_or_else(|| Error::Invalid(format!("{name}: unknown schema {i}")))
    };
    let member = |wire: WireMember| -> Result<Member> {
        Ok(match wire {
            WireMember::State(i) => Member::State(schema(i)?),
            WireMember::Event(i) => Member::Event(schema(i)?),
            WireMember::Method(a, r) => Member::Method {
                args: schema(a)?,
                result: schema(r)?,
            },
            WireMember::Keyed(i, key) => Member::Keyed {
                schema: schema(i)?,
                key: key.map(|k| k.host()).transpose()?,
            },
            WireMember::Queries(i, args) => Member::Queries {
                item: schema(i)?,
                args: args
                    .into_iter()
                    .map(|(k, i)| Ok((k, schema(i)?)))
                    .collect::<Result<_>>()?,
            },
        })
    };
    let params = declaration
        .params
        .into_iter()
        .map(|(k, i)| Ok((k, schema(i)?)))
        .collect::<Result<_>>()?;
    let grantable: std::collections::BTreeSet<String> = declaration.grantable.into_iter().collect();
    let mut members = IndexMap::new();
    for (k, m) in declaration.members {
        let mut built = member(m)?;
        if grantable.contains(&k) {
            built = schema::grantable(built);
        }
        members.insert(k, built);
    }
    let flags: IndexMap<String, MessageData> = declaration.flags.into_iter().collect();
    let mut contract = if let Some(route) = declaration.route {
        let host = route.host()?;
        Contract::remote(
            name,
            declaration.version,
            params,
            members,
            flags,
            Arc::new(move |params| {
                let fields = match route {
                    Route::Server => IndexMap::new(),
                    Route::Session => IndexMap::from([(
                        "id".into(),
                        params
                            .get("session")
                            .cloned()
                            .ok_or_else(|| Error::Invalid("missing session".into()))?,
                    )]),
                };
                host.address(JsonValue::Object(fields))
            }),
        )?
    } else {
        Contract::local(name, declaration.version, params, members)?
    };
    for edits in declaration.history {
        contract = contract.evolve(|editor| {
            for edit in edits {
                match edit {
                    Edit::Put(k, m, add) => editor.put(&k, member(m)?, add)?,
                    Edit::Remove(k, kind) => editor.remove(
                        &k,
                        match kind {
                            RemovedKind::State => MemberKind::State,
                            RemovedKind::Methods => MemberKind::Method,
                        },
                    )?,
                    Edit::Args(k, i) => editor.method_args(&k, schema(i)?)?,
                    Edit::Result(k, i) => editor.method_result(&k, schema(i)?)?,
                    Edit::Method(k, a, r) => editor.method(&k, schema(a)?, schema(r)?)?,
                };
            }
            Ok(())
        })?;
    }
    if let Some(i) = declaration.admission {
        contract = contract.with_admission(schema(i)?)?;
    }
    Ok(contract)
}

//! A project coordinator's worker side: restricts main conversation tools when coordinating,
//! restores default tools if the session stopped being one, and injects the live coordinator
//! prompt section naming its project.

use std::{sync::Arc, time::Duration};

use pi_rs_chord::{
    Error, Result,
    context::Context,
    contracts::Contract,
    delta::Segment,
    host::{Facet, Members, ServeOptions, define_facet},
    json::JsonValue,
    state::Source,
};
use pi_rs_durable::{
    documents::resolve_address,
    harness::{AGENT_DOC, Extension, PromptSection, define_extension},
    session::Error as DurableError,
};
use serde_json::{Value, json};

use crate::{
    api::v1::{
        p2_contracts::lookup,
        worker::{WorkerProcess, worker_of},
    },
    runtime::main_conversation::{is_top_level, main_conversation},
};

use super::COORDINATOR_INIT;

fn durable_error(error: impl std::fmt::Display) -> Error {
    Error::Invalid(error.to_string())
}

/// Tools offered and enabled for a project coordinator's main conversation.
pub const COORDINATOR_TOOLS: &[&str] = &[
    "conversations",
    "codemode",
    "history_search",
    "history_read",
    "history_handoff",
];

fn same_tools(value: Option<&Value>) -> bool {
    let Some(items) = value.and_then(Value::as_array) else {
        return false;
    };
    items.len() == COORDINATOR_TOOLS.len()
        && items
            .iter()
            .zip(COORDINATOR_TOOLS.iter())
            .all(|(actual, expected)| actual.as_str() == Some(*expected))
}

async fn set_tools(
    worker: &WorkerProcess,
    tools: Option<&[&str]>,
    context: &Context,
) -> Result<()> {
    let harness = worker.harness()?;
    let durable = &harness.durable;
    let main = main_conversation(&durable.session, context)
        .await
        .map_err(durable_error)?;
    let address = resolve_address(&AGENT_DOC, Some(main), None).map_err(durable_error)?;
    let snapshot = durable
        .snapshot(&AGENT_DOC, &address, context)
        .await
        .map_err(durable_error)?;
    let restricted = snapshot
        .as_ref()
        .is_some_and(|doc| same_tools(doc.get("tools")) && same_tools(doc.get("modelTools")));
    if restricted == tools.is_some() {
        return Ok(());
    }
    let tools_owned: Option<Vec<String>> =
        tools.map(|t| t.iter().map(|s| (*s).to_owned()).collect());
    durable
        .session
        .commit(
            async |tx| {
                let doc = tx.doc(&AGENT_DOC, &address, None).await?;
                match &tools_owned {
                    Some(list) => {
                        doc.set(&[Segment::Key("tools".into())], json!(list).into())?;
                        doc.set(&[Segment::Key("modelTools".into())], json!(list).into())?;
                    }
                    None => {
                        let current = doc.value()?.to_json().to_serde()?;
                        if current.get("tools").is_some() {
                            doc.delete(&[Segment::Key("tools".into())])?;
                        }
                        if current.get("modelTools").is_some() {
                            doc.delete(&[Segment::Key("modelTools".into())])?;
                        }
                    }
                }
                Ok(())
            },
            context,
        )
        .await
        .map_err(|error| Error::Invalid(error.to_string()))
}

fn coordinator_extension(worker: &Arc<WorkerProcess>, project: Source) -> Extension {
    let worker_ref = Arc::downgrade(worker);
    define_extension(Extension {
        name: "p2-project-coordinator".into(),
        sections: vec![PromptSection {
            key: "project-coordinator".into(),
            tag: true,
            render: Arc::new(move |input, context| {
                let worker_ref = worker_ref.clone();
                let project = project.clone();
                Box::pin(async move {
                    let Some(id) = input.get("conversationId").and_then(Value::as_u64) else {
                        return Ok(None);
                    };
                    let worker = worker_ref
                        .upgrade()
                        .ok_or_else(|| DurableError::invalid("Worker closed"))?;
                    let harness = worker.harness().map_err(durable_error)?;
                    if !is_top_level(&harness.durable.session, id, context)
                        .await
                        .map_err(durable_error)?
                    {
                        return Ok(None);
                    }
                    let current = project
                        .value()
                        .map_err(durable_error)?
                        .to_json()
                        .to_serde()
                        .map_err(|error| DurableError::invalid(error.to_string()))?;
                    Ok(current.as_str().map(coordinator_prompt))
                })
            }),
        }],
        ..Default::default()
    })
}

pub fn coordinator_prompt(project: &str) -> String {
    format!(
        "You are the coordinator of the project \"{project}\": the session the owner opens by clicking the project. You do not do the work yourself. You keep track of the project's sessions, answer questions about them, start new sessions for work, and steer, stop, archive and restore them.\n\n\
        - The conversations tool does all of it: list (each session's ID, title, state, model, location and project, and the projects with their places; this project's sessions first), answer, send, create, stop, archive, restore.\n\
        - Your sessions are the ones whose project is \"{project}\". Leave other projects' sessions alone unless the owner asks.\n\
        - Starting work: create a session; it joins the project. Without cwd it starts at the project's default place; give cwd for a subfolder or another checkout (env for another machine). No model unless the owner names one (it gets yours); a short title. In its first message say what to do and to report back to your ID with conversations send when done. Start sessions, never subagents.\n\
        - Prefer one codemode script over several tool calls, and return only what the owner needs. Example: list, then the answers of the project's working sessions in parallel, then a few lines each.\n\
        - Never read or change files yourself; a session of the project does.\n\
        - Status questions: always look (list, answer); never answer from memory, sessions change while you are idle.\n\
        - Earlier details of this conversation stay reachable with history_search and history_read after a compaction."
    )
}

pub fn worker_facet() -> Result<Facet> {
    let coordinated_contract = Arc::new(lookup("p2.coordinated-project")?);
    let runtime_contract = Arc::new(Contract::local(
        "p2.project-coordinator-runtime",
        1,
        Vec::new(),
        Default::default(),
    )?);

    Ok(define_facet(move |host| {
        let host_handle = host.host();
        let worker = worker_of(&host_handle)?;
        let coordinated_contract = coordinated_contract.clone();
        let is_coordinator = worker
            .init
            .values
            .get(COORDINATOR_INIT)
            .and_then(Value::as_bool)
            == Some(true);

        host.serve(
            runtime_contract.clone(),
            move |_, _, object| {
                let worker = worker.clone();
                if !is_coordinator {
                    let init_worker = worker.clone();
                    object.on_live(move |ctx| {
                        let worker = init_worker.clone();
                        Box::pin(async move {
                            while worker.harness().is_err() {
                                if worker.stopping() || ctx.context.is_aborted() {
                                    return Ok(());
                                }
                                tokio::time::sleep(Duration::from_millis(5)).await;
                            }
                            let _ = set_tools(&worker, None, &ctx.context).await;
                            Ok(())
                        })
                    });
                    return Ok(Members::new());
                }

                let coordinated = object.get(
                    coordinated_contract.clone(),
                    JsonValue::from_serde(json!({})),
                )?;
                let project_src = coordinated.member("project")?;
                let extension = coordinator_extension(&worker, project_src);
                let ext_name = extension.name.clone();
                worker.registries.extensions.install(extension)?;
                let uninstall_worker = worker.clone();
                object.on_live(move |ctx| {
                    let worker = worker.clone();
                    Box::pin(async move {
                        while worker.harness().is_err() {
                            if worker.stopping() || ctx.context.is_aborted() {
                                return Ok(());
                            }
                            tokio::time::sleep(Duration::from_millis(5)).await;
                        }
                        let _ = set_tools(&worker, Some(COORDINATOR_TOOLS), &ctx.context).await;
                        if let Some(signal) = ctx.context.abort_signal() {
                            signal.cancelled().await;
                        }
                        Ok(())
                    })
                });
                let _ = object.open(
                    |_| Box::pin(async { Ok(()) }),
                    move |_, _| {
                        let worker = uninstall_worker.clone();
                        let ext_name = ext_name.clone();
                        Box::pin(async move {
                            let _ = worker.registries.extensions.uninstall(&ext_name);
                            Ok(())
                        })
                    },
                );
                Ok(Members::new())
            },
            ServeOptions::default(),
        )
    }))
}

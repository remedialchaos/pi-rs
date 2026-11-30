//! `MainPane::Workspace` view: collapsible directory tree, Changes, remote content Search,
//! real Review Comments with inline line-range creation, file upload/download triggers,
//! and rich file viewers (Markdown via `pulldown-cmark`, Image/SVG preview, code/diff view)
//! (upstream `apps/p2/plugins/workspace/{Workspace.tsx,file.tsx}`).

use crate::browser_plugins::{
    WorkspaceReviewComment, WorkspaceTreeNode, WorkspaceView, build_workspace_tree,
    format_workspace_review_message, workspace_preview_kind,
};
use crate::markdown::{highlight_code, render_diff_html, render_html};
use crate::state::navigation::WorkspaceTab;
use crate::ui::chat::inline_artifact_srcdoc;
use leptos::prelude::*;
use std::collections::HashSet;

fn render_tree_nodes(
    nodes: Vec<WorkspaceTreeNode>,
    depth: usize,
    expanded: RwSignal<HashSet<String>>,
    on_select_file: Callback<String>,
    on_expand_dir: Option<Callback<String>>,
) -> AnyView {
    view! {
        <ul class="plugin-list workspace-tree" data-depth=depth.to_string()>
            {nodes.into_iter().map(|node| {
                let path = node.path.clone();
                let name = node.name.clone();
                let is_dir = node.is_dir;
                let children = node.children;
                let indent = format!("padding-left: {}px", depth.min(8) * 14);
                if is_dir {
                    let p_attr = path.clone();
                    let p_toggle = path.clone();
                    let p_check = path.clone();
                    let p_check2 = path.clone();
                    let p_open = path.clone();
                    let children_sig = StoredValue::new(children);
                    view! {
                        <li class="workspace-tree-dir" data-path=p_attr>
                            <button
                                type="button"
                                class="workspace-dir-btn"
                                style=indent
                                aria-expanded=move || expanded.with(|s| s.contains(&p_check)).to_string()
                                on:click=move |_| {
                                    let opening = !expanded.with_untracked(|s| s.contains(&p_toggle));
                                    expanded.update(|s| {
                                        if opening {
                                            s.insert(p_toggle.clone());
                                        } else {
                                            s.remove(&p_toggle);
                                        }
                                    });
                                    if opening && let Some(cb) = on_expand_dir {
                                        cb.run(p_toggle.clone());
                                    }
                                }
                            >
                                {move || if expanded.with(|s| s.contains(&p_check2)) {
                                    format!("▾ {name}/")
                                } else {
                                    format!("▸ {name}/")
                                }}
                            </button>
                            {move || {
                                let open = expanded.with(|s| s.contains(&p_open));
                                open.then(|| {
                                    let kids = children_sig.get_value();
                                    (!kids.is_empty()).then(|| {
                                        render_tree_nodes(kids, depth + 1, expanded, on_select_file, on_expand_dir)
                                    })
                                })
                            }}
                        </li>
                    }.into_any()
                } else {
                    let p_attr = path.clone();
                    let p_click = path.clone();
                    view! {
                        <li class="workspace-tree-file" data-path=p_attr>
                            <button
                                type="button"
                                style=indent
                                on:click=move |_| on_select_file.run(p_click.clone())
                            >{name}</button>
                        </li>
                    }.into_any()
                }
            }).collect_view()}
        </ul>
    }
    .into_any()
}

/// Builds the `/workspace-file` URL used for media previews and downloads.
pub fn workspace_file_url(session_id: &str, conversation_id: u64, path: &str) -> String {
    format!("/workspace-file?session={session_id}&conversation={conversation_id}&path={path}")
}

/// Renders the workspace main pane (`data-testid="workspace-pane"`).
#[component]
pub fn WorkspacePane(
    state: Signal<WorkspaceView>,
    active_tab: RwSignal<WorkspaceTab>,
    wrap_lines: RwSignal<bool>,
    on_back_to_chat: Callback<()>,
    on_open_terminal: Callback<()>,
    on_select_file: Callback<String>,
    on_toggle_wrap: Callback<bool>,
    on_refresh_changes: Callback<()>,
    #[prop(optional)] session_id: Option<Signal<Option<String>>>,
    #[prop(optional)] conversation_id: Option<Signal<u64>>,
    #[prop(optional)] on_search: Option<Callback<String>>,
    #[prop(optional)] on_list_dir: Option<Callback<String>>,
    #[prop(optional)] on_add_comment: Option<Callback<WorkspaceReviewComment>>,
    #[prop(optional)] on_remove_comment: Option<Callback<String>>,
    #[prop(optional)] on_send_comments: Option<Callback<String>>,
    #[prop(optional)] on_upload_file: Option<Callback<(String, Vec<u8>)>>,
) -> impl IntoView {
    let search_q = RwSignal::new(String::new());
    let expanded_dirs = RwSignal::new(HashSet::<String>::new());
    let preview_mode = RwSignal::new(true);
    let comment_start = RwSignal::new("1".to_owned());
    let comment_end = RwSignal::new("1".to_owned());
    let comment_body = RwSignal::new(String::new());
    let next_comment_seq = RwSignal::new(1u64);

    view! {
        <div class="workspace-pane" data-testid="workspace-pane" data-wrap=move || wrap_lines.get().to_string()>
            <header class="workspace-toolbar">
                <button type="button" class="button small" data-testid="pane-btn-chat" on:click=move |_| on_back_to_chat.run(())>"Back to Chat"</button>
                <button type="button" class="button small" on:click=move |_| on_open_terminal.run(())>"Terminal"</button>
                <div class="workspace-tabs" role="tablist">
                    <button
                        type="button"
                        role="tab"
                        aria-selected=move || (active_tab.get() == WorkspaceTab::Files).to_string()
                        on:click=move |_| active_tab.set(WorkspaceTab::Files)
                    >"Files"</button>
                    <button
                        type="button"
                        role="tab"
                        aria-selected=move || (active_tab.get() == WorkspaceTab::Changes).to_string()
                        on:click=move |_| {
                            active_tab.set(WorkspaceTab::Changes);
                            on_refresh_changes.run(());
                        }
                    >"Changes"</button>
                    <button
                        type="button"
                        role="tab"
                        aria-selected=move || (active_tab.get() == WorkspaceTab::Search).to_string()
                        on:click=move |_| active_tab.set(WorkspaceTab::Search)
                    >"Search"</button>
                    <button
                        type="button"
                        role="tab"
                        data-testid="workspace-tab-comments"
                        aria-selected=move || (active_tab.get() == WorkspaceTab::Comments).to_string()
                        on:click=move |_| active_tab.set(WorkspaceTab::Comments)
                    >
                        {move || {
                            let n = state.with(|ws| ws.comments.len());
                            if n > 0 { format!("Comments ({n})") } else { "Comments".to_owned() }
                        }}
                    </button>
                </div>
                <label class="button small workspace-upload-btn" data-testid="workspace-upload-trigger">
                    "Upload"
                    <input
                        type="file"
                        style="display:none"
                        on:change=move |ev| {
                            #[cfg(target_arch = "wasm32")]
                            {
                                use wasm_bindgen::JsCast;
                                let Some(cb) = on_upload_file else { return; };
                                if let Some(target) = ev.target().and_then(|t| t.dyn_into::<web_sys::HtmlInputElement>().ok())
                                    && let Ok(files_val) = js_sys::Reflect::get(&target, &"files".into())
                                    && let Ok(file) = js_sys::Reflect::get_u32(&files_val, 0)
                                    && !file.is_undefined()
                                    && !file.is_null()
                                {
                                    let name = js_sys::Reflect::get(&file, &"name".into())
                                        .ok()
                                        .and_then(|v| v.as_string())
                                        .unwrap_or_else(|| "upload.bin".to_owned());
                                    if let Ok(arr_fn) = js_sys::Reflect::get(&file, &"arrayBuffer".into())
                                        .and_then(|v| v.dyn_into::<js_sys::Function>())
                                        && let Ok(prom_val) = arr_fn.call0(&file)
                                        && let Ok(prom) = prom_val.dyn_into::<js_sys::Promise>()
                                    {
                                        wasm_bindgen_futures::spawn_local(async move {
                                            if let Ok(buf) = wasm_bindgen_futures::JsFuture::from(prom).await {
                                                let bytes = js_sys::Uint8Array::new(&buf).to_vec();
                                                cb.run((name, bytes));
                                            }
                                        });
                                    }
                                    target.set_value("");
                                }
                            }
                            #[cfg(not(target_arch = "wasm32"))]
                            let _ = (&ev, &on_upload_file);
                        }
                    />
                </label>
                <button
                    type="button"
                    class="button small"
                    on:click=move |_| {
                        let next = !wrap_lines.get_untracked();
                        wrap_lines.set(next);
                        on_toggle_wrap.run(next);
                    }
                >
                    {move || if wrap_lines.get() { "No Wrap" } else { "Wrap" }}
                </button>
            </header>
            <div class="workspace-body">
                {move || {
                    let ws = state.get();
                    match active_tab.get() {
                        WorkspaceTab::Changes => view! {
                            <ul class="plugin-list" data-testid="workspace-changes">
                                {ws.changes.into_iter().map(|c| {
                                    let p = c.path.clone();
                                    view! {
                                        <li>
                                            <button type="button" on:click=move |_| on_select_file.run(p.clone())>
                                                {format!("[{}] {}", c.status, c.path)}
                                            </button>
                                        </li>
                                    }
                                }).collect_view()}
                            </ul>
                        }.into_any(),
                        WorkspaceTab::Search => {
                            let matches = ws.search_matches;
                            let truncated = ws.search_truncated;
                            let query_shown = ws.search_query;
                            view! {
                                <div class="workspace-search" data-testid="workspace-search">
                                    <form
                                        class="panel-form"
                                        on:submit=move |ev| {
                                            ev.prevent_default();
                                            let q = search_q.get_untracked().trim().to_owned();
                                            if !q.is_empty() && let Some(cb) = on_search {
                                                cb.run(q);
                                            }
                                        }
                                    >
                                        <input
                                            type="search"
                                            placeholder="Search file contents (ripgrep)..."
                                            data-testid="workspace-search-input"
                                            prop:value=move || search_q.get()
                                            on:input=move |ev| search_q.set(event_target_value(&ev))
                                        />
                                        <button type="submit" class="button small" data-testid="workspace-search-submit">"Search"</button>
                                    </form>
                                    {(!query_shown.is_empty() && matches.is_empty()).then(|| view! {
                                        <p class="small muted">{format!("No matches for \"{query_shown}\".")}</p>
                                    })}
                                    <ul class="plugin-list" data-testid="workspace-search-results">
                                        {matches.into_iter().map(|m| {
                                            let path = m.path.clone();
                                            let line = m.line;
                                            let snippet: String = m.text.trim().chars().take(120).collect();
                                            view! {
                                                <li class="workspace-search-hit">
                                                    <button type="button" on:click=move |_| {
                                                        comment_start.set(line.to_string());
                                                        comment_end.set(line.to_string());
                                                        on_select_file.run(path.clone());
                                                    }>
                                                        <span class="mono small">{format!("{}:{line}", m.path)}</span>
                                                        <span class="muted small">{format!(" — {snippet}")}</span>
                                                    </button>
                                                </li>
                                            }
                                        }).collect_view()}
                                    </ul>
                                    {truncated.then(|| view! {
                                        <p class="small muted">"More matches were truncated."</p>
                                    })}
                                </div>
                            }.into_any()
                        }
                        WorkspaceTab::Comments => {
                            let comments = ws.comments;
                            let send_batch = comments.clone();
                            view! {
                                <div class="workspace-comments" data-testid="workspace-comments">
                                    {(!comments.is_empty()).then(|| on_send_comments.map(|cb| {
                                        let msg = format_workspace_review_message(&send_batch);
                                        view! {
                                            <div class="row-actions">
                                                <button
                                                    type="button"
                                                    class="button small primary"
                                                    data-testid="workspace-send-all-comments"
                                                    on:click=move |_| cb.run(msg.clone())
                                                >"Send All Review Comments"</button>
                                            </div>
                                        }
                                    }))}
                                    {if comments.is_empty() {
                                        view! {
                                            <p class="small muted">"No review comments yet. Select a file and add a line-range comment."</p>
                                        }.into_any()
                                    } else {
                                        view! {
                                            <ul class="plugin-list">
                                                {comments.into_iter().map(|c| {
                                                    let cid = c.id.clone();
                                                    let cpath = c.path.clone();
                                                    let one_msg = format_workspace_review_message(std::slice::from_ref(&c));
                                                    let range = if c.start_line == c.end_line {
                                                        format!("L{}", c.start_line)
                                                    } else {
                                                        format!("L{}-{}", c.start_line, c.end_line)
                                                    };
                                                    view! {
                                                        <li class="line-comment" data-comment=c.id.clone()>
                                                            <button type="button" on:click=move |_| on_select_file.run(cpath.clone())>
                                                                <strong class="mono small">{format!("{}:{range}", c.path)}</strong>
                                                            </button>
                                                            {(!c.quote.is_empty()).then(|| view! {
                                                                <pre class="small muted">{c.quote.clone()}</pre>
                                                            })}
                                                            <p class="small">{c.text.clone()}</p>
                                                            <div class="row-actions">
                                                                {on_send_comments.map(|cb| view! {
                                                                    <button type="button" class="button small" on:click=move |_| cb.run(one_msg.clone())>"Send"</button>
                                                                })}
                                                                {on_remove_comment.map(|cb| view! {
                                                                    <button type="button" class="button small" on:click=move |_| cb.run(cid.clone())>"Delete"</button>
                                                                })}
                                                            </div>
                                                        </li>
                                                    }
                                                }).collect_view()}
                                            </ul>
                                        }.into_any()
                                    }}
                                </div>
                            }.into_any()
                        }
                        WorkspaceTab::Files | WorkspaceTab::Terminal => {
                            let tree = build_workspace_tree(&ws.files);
                            view! {
                                <div class="workspace-files-tree" data-testid="workspace-files">
                                    {render_tree_nodes(tree, 0, expanded_dirs, on_select_file, on_list_dir)}
                                </div>
                            }.into_any()
                        }
                    }
                }}
                {move || {
                    let ws = state.get();
                    ws.selected_path.map(|path| {
                        let ext = path.rsplit('.').next();
                        let preview_kind = workspace_preview_kind(&path);
                        let content = ws.selected_content.unwrap_or_default();
                        let file_comments: Vec<WorkspaceReviewComment> = ws
                            .comments
                            .iter()
                            .filter(|c| c.path == path)
                            .cloned()
                            .collect();
                        let download_href = session_id
                            .and_then(|s| s.get())
                            .map(|sid| workspace_file_url(&sid, conversation_id.map_or(1, |c| c.get()), &path));
                        let path_for_comment = path.clone();
                        let content_for_comment = content.clone();
                        let file_name = path.rsplit('/').next().unwrap_or(&path).to_owned();

                        view! {
                            <div class="workspace-preview-wrap">
                                <div class="workspace-bar">
                                    <span class="workspace-path mono small">{path.clone()}</span>
                                    {(preview_kind != "code").then(|| view! {
                                        <button
                                            type="button"
                                            class="button small"
                                            data-testid="workspace-preview-toggle"
                                            on:click=move |_| preview_mode.update(|p| *p = !*p)
                                        >
                                            {move || if preview_mode.get() { "Source" } else { "Preview" }}
                                        </button>
                                    })}
                                    {download_href.clone().map(|href| view! {
                                        <a
                                            class="button small"
                                            data-testid="workspace-download-link"
                                            href=href
                                            download=file_name
                                        >"Download"</a>
                                    })}
                                </div>
                                {if let Some(before) = ws.selected_before {
                                    let diff_html = render_diff_html(&before, &content);
                                    view! {
                                        <div class="workspace-preview" data-testid="workspace-diff">
                                            <div inner_html=diff_html></div>
                                        </div>
                                    }.into_any()
                                } else if preview_mode.get() && preview_kind == "markdown" {
                                    let md_html = render_html(&content);
                                    view! {
                                        <div class="workspace-preview workspace-markdown elanor-markdown" data-testid="workspace-markdown-preview" inner_html=md_html></div>
                                    }.into_any()
                                } else if preview_mode.get() && preview_kind == "image" {
                                    let src = download_href.unwrap_or_default();
                                    view! {
                                        <div class="workspace-preview workspace-media" data-testid="workspace-image-preview">
                                            <img class="file-media" src=src alt=path.clone() />
                                        </div>
                                    }.into_any()
                                } else if preview_mode.get() && preview_kind == "svg" {
                                    let doc = inline_artifact_srcdoc("svg", &content);
                                    view! {
                                        <div class="workspace-preview workspace-media" data-testid="workspace-svg-preview">
                                            <iframe
                                                class="views-frame artifact-frame inline"
                                                sandbox="allow-scripts"
                                                referrerpolicy="no-referrer"
                                                srcdoc=doc
                                            ></iframe>
                                        </div>
                                    }.into_any()
                                } else {
                                    let code_html = highlight_code(&content, ext);
                                    view! {
                                        <div class="workspace-preview" data-testid="workspace-file-preview">
                                            <pre class="code-block"><code inner_html=code_html></code></pre>
                                        </div>
                                    }.into_any()
                                }}
                                <form
                                    class="panel-form workspace-comment-form"
                                    data-testid="workspace-comment-form"
                                    on:submit=move |ev| {
                                        ev.prevent_default();
                                        let text = comment_body.get_untracked().trim().to_owned();
                                        if text.is_empty() {
                                            return;
                                        }
                                        let start = comment_start.get_untracked().trim().parse::<u64>().unwrap_or(1).max(1);
                                        let end = comment_end.get_untracked().trim().parse::<u64>().unwrap_or(start).max(start);
                                        let quote = content_for_comment
                                            .lines()
                                            .enumerate()
                                            .filter(|(i, _)| {
                                                let ln = (*i as u64) + 1;
                                                ln >= start && ln <= end
                                            })
                                            .map(|(_, l)| l)
                                            .collect::<Vec<_>>()
                                            .join("\n");
                                        let seq = next_comment_seq.get_untracked();
                                        next_comment_seq.set(seq + 1);
                                        if let Some(cb) = on_add_comment {
                                            cb.run(WorkspaceReviewComment {
                                                id: format!("rc-{seq}"),
                                                path: path_for_comment.clone(),
                                                start_line: start,
                                                end_line: end,
                                                quote,
                                                text,
                                            });
                                        }
                                        comment_body.set(String::new());
                                    }
                                >
                                    <input
                                        type="number"
                                        min="1"
                                        placeholder="Start line"
                                        data-testid="workspace-comment-start"
                                        prop:value=move || comment_start.get()
                                        on:input=move |ev| comment_start.set(event_target_value(&ev))
                                    />
                                    <input
                                        type="number"
                                        min="1"
                                        placeholder="End line"
                                        data-testid="workspace-comment-end"
                                        prop:value=move || comment_end.get()
                                        on:input=move |ev| comment_end.set(event_target_value(&ev))
                                    />
                                    <input
                                        type="text"
                                        placeholder="Add review comment on line range..."
                                        data-testid="workspace-comment-input"
                                        prop:value=move || comment_body.get()
                                        on:input=move |ev| comment_body.set(event_target_value(&ev))
                                    />
                                    <button type="submit" class="button small" data-testid="workspace-comment-add">"Add Comment"</button>
                                </form>
                                {(!file_comments.is_empty()).then(|| view! {
                                    <div class="workspace-inline-comments" data-testid="workspace-inline-comments">
                                        {file_comments.into_iter().map(|c| {
                                            let cid = c.id.clone();
                                            view! {
                                                <div class="line-comment">
                                                    <span class="mono small">{format!("L{}-{}: {}", c.start_line, c.end_line, c.text)}</span>
                                                    {on_remove_comment.map(|cb| view! {
                                                        <button type="button" class="button small" on:click=move |_| cb.run(cid.clone())>"×"</button>
                                                    })}
                                                </div>
                                            }
                                        }).collect_view()}
                                    </div>
                                })}
                            </div>
                        }
                    })
                }}
            </div>
        </div>
    }
}

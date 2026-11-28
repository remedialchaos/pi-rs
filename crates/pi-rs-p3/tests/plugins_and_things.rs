use indexmap::IndexMap;
use pi_rs_chord::{context::Context, host::Admission};
use pi_rs_p3::{
    api::v1::{testing::open_test_store, web::route_of},
    plugins::{
        backup::set_session_outbox,
        canvas::{BOARD_HEIGHT, BOARD_WIDTH, CanvasStore, PlacedShape, Shape, valid_coordinate},
        checklist::{ChecklistItem, ChecklistStore},
        harness::{HarnessRuntime, Location},
        layout::{
            MIN_SHARE, PaneEdge, PaneNode, SplitDirection, activate_pane, close_pane, open_pane,
            pane_tree, panes_of, resize_split, split_group, tidy,
        },
        notes::NotesStore,
        people::{PeopleStore, Person},
        prompt::{discover_skills, read_skill},
        things::{
            Caller, DefaultGrants, GrantRow, Item, KindInfo, MAKE_ANY, Makers, OPEN, Party, Source,
            Stacking, ThingRow, ThingsStore, TickDeclaration, TickFor, WorkspaceRow, Workspaces,
            admit_thing, can_make, effective_ticks,
        },
        tools::{CODING_TOOL_TICKS, coding_tools_kind},
    },
    web::default_web_components,
};
use serde_json::json;

fn note_kind(stacking: Stacking) -> KindInfo {
    let mut ticks = IndexMap::new();
    ticks.insert(
        "read".into(),
        TickDeclaration {
            label: "Read".into(),
            r#for: TickFor::All,
            gives: vec!["title".into(), "body".into()],
            is_flag: false,
        },
    );
    ticks.insert(
        "write".into(),
        TickDeclaration {
            label: "Write".into(),
            r#for: TickFor::All,
            gives: vec!["edit".into()],
            is_flag: false,
        },
    );
    KindInfo {
        name: "notes.note".into(),
        contract: "notes.note".into(),
        makers: Makers::Anyone,
        workspaces: Workspaces::Many,
        stacking,
        is_workspace: false,
        ticks,
        default_grants: DefaultGrants::default(),
        settings: vec![],
    }
}

#[test]
fn things_open_withhold_blocks_all_routes_and_make_ticks_admit() {
    let store = ThingsStore::open_in_memory().expect("things store");
    store
        .put_workspace(&WorkspaceRow {
            id: "ws1".into(),
            parent: None,
            shows_things: true,
            shows_people: true,
        })
        .expect("ws1");
    store
        .put_thing(&ThingRow {
            id: "n1".into(),
            kind: "notes.note".into(),
            name: "N1".into(),
            view: None,
            settings: json!({}),
            created_by: Source::Person {
                person: "p1".into(),
            },
            created_at: 1,
        })
        .expect("n1");
    store
        .set_grant(&GrantRow {
            workspace: "ws1".into(),
            thing: Some("n1".into()),
            party: Party::Everyone,
            tick: "read".into(),
            give: true,
        })
        .expect("grant read");

    let kind = note_kind(Stacking::All);
    let caller = Caller::Person {
        person: "p1".into(),
    };
    assert!(matches!(
        admit_thing(&store, &kind, "ws1", "n1", &caller, &[]),
        Admission::Allow { .. }
    ));

    // Withholding @open blocks even when read was granted.
    store
        .set_grant(&GrantRow {
            workspace: "ws1".into(),
            thing: Some("n1".into()),
            party: Party::Everyone,
            tick: OPEN.into(),
            give: false,
        })
        .expect("withhold @open");
    assert!(matches!(
        admit_thing(&store, &kind, "ws1", "n1", &caller, &[]),
        Admission::Deny { .. }
    ));

    // @make:* grants making any kind in ws1.
    assert!(!can_make(&store, "ws1", "notes.note", &caller, &[]));
    store
        .set_grant(&GrantRow {
            workspace: "ws1".into(),
            thing: None,
            party: Party::Everyone,
            tick: MAKE_ANY.into(),
            give: true,
        })
        .expect("grant @make:*");
    assert!(can_make(&store, "ws1", "notes.note", &caller, &[]));
}

#[test]
fn things_hierarchy_respects_shows_things_and_hidden_switch() {
    let store = ThingsStore::open_in_memory().expect("things store");
    store
        .put_workspace(&WorkspaceRow {
            id: "root".into(),
            parent: None,
            shows_things: false,
            shows_people: true,
        })
        .expect("root");
    store
        .put_workspace(&WorkspaceRow {
            id: "child".into(),
            parent: Some("root".into()),
            shows_things: true,
            shows_people: true,
        })
        .expect("child");
    store
        .set_grant(&GrantRow {
            workspace: "root".into(),
            thing: Some("n1".into()),
            party: Party::Everyone,
            tick: "read".into(),
            give: true,
        })
        .expect("grant on root");

    let kind = note_kind(Stacking::All);
    let caller = Caller::Person {
        person: "p1".into(),
    };
    // root has shows_things = false, so child does not inherit root's grant.
    let ticks = effective_ticks(&store, &kind, "child", "n1", &caller, &[]).expect("ticks");
    assert!(!ticks.contains("read"));

    // Hiding n1 in child blocks access there.
    store
        .set_switch("child", &Item::Thing { thing: "n1".into() }, false)
        .expect("hide");
    assert!(effective_ticks(&store, &kind, "child", "n1", &caller, &[]).is_none());
}

#[test]
fn people_notes_checklist_canvas_prompt_tools_layout_and_web() {
    let people = PeopleStore::open_in_memory().expect("people");
    let owner = people.ensure_owner("p-owner", "Owner").expect("owner");
    assert!(owner.owner);
    people
        .put_person(&Person {
            id: "p2".into(),
            name: "Guest".into(),
            owner: false,
        })
        .expect("p2");
    assert!(
        !people
            .remove_person("p-owner")
            .expect("cannot remove owner")
    );
    assert!(people.remove_person("p2").expect("remove p2"));

    let notes = NotesStore::open_in_memory().expect("notes");
    let n = notes.put("n1", "Title", "Body").expect("put note");
    assert_eq!(n.revision, 1);
    let n2 = notes.put("n1", "Title", "Body 2").expect("update note");
    assert_eq!(n2.revision, 2);

    let checklist = ChecklistStore::open_in_memory().expect("checklist");
    checklist
        .put_item(
            "c1",
            &ChecklistItem {
                id: "i1".into(),
                text: "First".into(),
                done: false,
                order: 1,
            },
        )
        .expect("put item");
    assert_eq!(checklist.items("c1").len(), 1);

    let canvas = CanvasStore::new();
    assert!(valid_coordinate(BOARD_WIDTH, BOARD_HEIGHT));
    assert!(!valid_coordinate(2.0 * BOARD_WIDTH + 1.0, 0.0));
    canvas.add_shape(
        "b1",
        PlacedShape {
            id: "s1".into(),
            author: "p1".into(),
            shape: Shape::Rect {
                x: 0.0,
                y: 0.0,
                w: 10.0,
                h: 10.0,
                color: "#000000".into(),
            },
        },
    );
    assert!(!canvas.remove_shape("b1", "s1", "p2", false));
    assert!(canvas.remove_shape("b1", "s1", "p2", true));

    let tmp = tempfile::tempdir().expect("tempdir");
    let skill_dir = tmp.path().join("my-skill");
    std::fs::create_dir_all(&skill_dir).expect("mkdir");
    std::fs::write(skill_dir.join("SKILL.md"), "# Skill\n").expect("write skill");
    let skills = discover_skills(tmp.path());
    assert_eq!(skills.len(), 1);
    assert_eq!(skills[0].name, "my-skill");
    let skill_text = read_skill(tmp.path(), "my-skill").expect("read skill");
    assert_eq!(skill_text.text, "# Skill\n");

    let tools = coding_tools_kind();
    assert_eq!(tools.name, "tools.coding");
    assert_eq!(CODING_TOOL_TICKS.len(), 4);

    let tree = activate_pane(pane_tree(&["a", "b"]), "b");
    assert_eq!(panes_of(&tree), vec!["a", "b"]);
    let resized = resize_split(&[0.5, 0.5], 0, -0.49);
    assert!((resized[0] - MIN_SHARE).abs() < 1e-9);

    let route = route_of("/coding/s1");
    assert_eq!(route.app.as_deref(), Some("coding"));
    assert_eq!(route.rest, vec!["s1"]);
    let comps = default_web_components();
    assert!(comps.get("transcript.view").is_some());
}

#[tokio::test]
async fn backup_switches_outbox_at_runtime_without_marker_file() {
    let store = open_test_store().await.expect("test store");
    let ctx = Context::background();
    set_session_outbox(&store, true, &ctx)
        .await
        .expect("enable outbox");
    set_session_outbox(&store, false, &ctx)
        .await
        .expect("disable outbox");
}

#[test]
fn layout_tidy_collapses_single_child_and_flattens_same_direction_splits() {
    let tree = open_pane(pane_tree(&["a"]), "b", "a");
    assert_eq!(panes_of(&tree), vec!["a", "b"]);
    let closed = close_pane(tree, "b").expect("remaining pane a");
    assert!(matches!(closed, PaneNode::Group { .. }));
    assert_eq!(panes_of(&closed), vec!["a"]);

    let nested = split_group(
        split_group(pane_tree(&["a"]), "g1", "b", PaneEdge::Right),
        "g1",
        "c",
        PaneEdge::Right,
    );
    let tidied = tidy(nested);
    match tidied {
        PaneNode::Split {
            direction,
            children,
            sizes,
        } => {
            assert_eq!(direction, SplitDirection::Row);
            assert_eq!(children.len(), 3);
            let sum: f64 = sizes.iter().sum();
            assert!((sum - 1.0).abs() < 1e-9);
        }
        PaneNode::Group { .. } => panic!("expected flattened split"),
    }
}

#[tokio::test]
async fn harness_creates_durable_session_and_tracks_subagents() {
    let runtime = HarnessRuntime::new(
        "s1",
        Location {
            environment: "local".into(),
            folder: "/tmp".into(),
        },
    )
    .await
    .expect("harness runtime");
    assert_eq!(runtime.info.session, "s1");
    let sub = runtime.spawn_subagent("sub1", "Helper");
    assert_eq!(sub.parent_session, "s1");
    assert_eq!(runtime.subagents().len(), 1);
}

#[test]
fn things_and_people_persist_to_sqlite_across_reopen() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("store.sqlite");
    {
        let things = ThingsStore::open_file(&db_path).expect("open things");
        things
            .put_workspace(&WorkspaceRow {
                id: "ws1".into(),
                parent: None,
                shows_things: true,
                shows_people: true,
            })
            .expect("put ws1");
        let people = PeopleStore::open_file(&db_path).expect("open people");
        people.ensure_owner("p-owner", "Owner").expect("owner");
    }
    let things2 = ThingsStore::open_file(&db_path).expect("reopen things");
    assert!(things2.get_workspace("ws1").is_some());
    let people2 = PeopleStore::open_file(&db_path).expect("reopen people");
    assert!(people2.get_person("p-owner").is_some_and(|p| p.owner));
}

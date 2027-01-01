//! The behaviours that would bite: the turn table, the deferral round trip,
//! and link repair after a note moves.

use uplink_core::feedback::{News, Reply};
use uplink_core::watch::Subject;
use uplink_core::{Actor, State, Turn, Workspace};

fn scratch(label: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "uplink-{label}-{}-{}",
        std::process::id(),
        uplink_core::time::now_ms()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn turn_falls_out_of_the_next_task() {
    let root = scratch("turn");
    let ws = Workspace::create(&root).unwrap();
    let u = ws.new_unit("Login loop on expiry").unwrap();
    assert_eq!(u.slug, "login-loop-on-expiry");
    assert_eq!(u.state(), State::Open);

    // No tasks yet: yours, to say what happens next.
    assert_eq!(u.turn(false), Turn::You);

    ws.add_task(&u.slug, Actor::Agent, None, "write the aggregation")
        .unwrap();
    let u = ws
        .add_task(
            &u.slug,
            Actor::Person("alex".into()),
            None,
            "review web#141",
        )
        .unwrap();
    assert_eq!(u.progress(), (0, 2));

    // An agent task with no live session is a dispatch you owe.
    assert_eq!(u.turn(false), Turn::You);
    let u = ws.turn(&u.slug, uplink_core::Phase::Agent).unwrap();
    assert_eq!(u.turn(true), Turn::Agent);
    assert_eq!(u.turn(false), Turn::You, "a dead session cannot wedge it");

    // The agent ticks its own task, and the unit becomes owed by a person.
    let u = ws.tick_task(&u.slug, 0).unwrap();
    let u = ws.turn(&u.slug, uplink_core::Phase::You).unwrap();
    assert_eq!(u.turn(true), Turn::Waiting("alex".into()));
    assert_eq!(u.progress(), (1, 2));

    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn deferral_round_trips_and_counts() {
    let root = scratch("defer");
    let ws = Workspace::create(&root).unwrap();
    let u = ws.new_unit("Bump the thing").unwrap();

    let later = uplink_core::time::now_ms() + 3_600_000;
    let u = ws.defer(&u.slug, Some(later), "vendor fix").unwrap();
    assert_eq!(u.state(), State::Deferred);
    assert_eq!(u.turn(false), Turn::Clock);
    assert_eq!(u.because(), Some("vendor fix"));
    assert_eq!(u.defers().0, 1);

    // Past its time it is back on the board before anything rewrites the file.
    let past = uplink_core::time::now_ms() - 1000;
    let u = ws.defer(&u.slug, Some(past), "vendor fix").unwrap();
    assert_eq!(u.state(), State::Deferred);
    assert_eq!(u.turn(false), Turn::You);
    assert!(u.due(uplink_core::time::now_ms()), "the clock has passed");

    // A due deferral comes back on the tick, and the reason goes with it.
    let surfaced = ws.surface_due();
    assert_eq!(surfaced.len(), 1);
    let u = ws.unit(&u.slug).unwrap();
    assert_eq!(u.state(), State::Open);
    assert_eq!(u.because(), None);
    assert_eq!(u.defers().0, 2, "the counter is never reset");

    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn prose_survives_every_write() {
    let root = scratch("prose");
    let ws = Workspace::create(&root).unwrap();
    let u = ws.new_unit("Thing").unwrap();

    let body = "---\nstate: open\n---\n\n# Thing\n\nA paragraph    with odd   spacing the agent wrote.\n\n## Tasks\n\n- [ ] `@you` do it\n\n## Scratch\n\n- [ ] not a task, just prose\n";
    std::fs::write(u.file(), body).unwrap();

    ws.tick_task(&u.slug, 0).unwrap();
    let after = std::fs::read_to_string(u.file()).unwrap();
    assert_eq!(
        after,
        body.replace("- [ ] `@you` do it", "- [x] `@you` do it")
    );

    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn a_moved_note_keeps_its_links() {
    let root = scratch("notes");
    let ws = Workspace::create(&root).unwrap();
    let note = ws
        .new_note(
            "Login loop",
            "## Root cause\n\nRefreshes before the expiry check.\n",
        )
        .unwrap();
    assert_eq!(note.id, "login-loop");
    assert_eq!(
        note.section("root-cause").unwrap(),
        "Refreshes before the expiry check."
    );

    let u = ws.new_unit("Fix it").unwrap();
    std::fs::write(
        u.file(),
        "# Fix it\n\n## Notes\n\n- [Login loop § Root cause](../../notes/login-loop.md#root-cause)\n",
    )
    .unwrap();

    let other = ws
        .new_note("Logout bug", "Same cause as [the gap](login-loop.md).\n")
        .unwrap();
    let (notes, units) = ws.backlinks("login-loop");
    assert_eq!((notes.len(), units.len()), (1, 1));

    // The agent reorganises the tree; only the directory part rots.
    let moved = root.join("notes/auth");
    std::fs::create_dir_all(&moved).unwrap();
    std::fs::rename(&note.path, moved.join("login-loop.md")).unwrap();

    assert_eq!(ws.repair_links().unwrap(), 2);
    let u = ws.unit(&u.slug).unwrap();
    assert_eq!(
        u.doc.notes()[0].target,
        "../../notes/auth/login-loop.md#root-cause"
    );
    let text = std::fs::read_to_string(&other.path).unwrap();
    assert!(text.contains("[the gap](auth/login-loop.md)"), "{text}");
    assert_eq!(ws.repair_links().unwrap(), 0, "a repaired link stays put");

    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn the_queue_is_longest_ignored_first() {
    let root = scratch("queue");
    let ws = Workspace::create(&root).unwrap();
    for title in ["First one", "Second one", "Third one"] {
        ws.new_unit(title).unwrap();
    }
    ws.mark_seen("second-one").unwrap();
    std::thread::sleep(std::time::Duration::from_millis(5));
    ws.mark_seen("first-one").unwrap();

    let q = ws.queue(|_| false);
    assert_eq!(q.on_you.len(), 3);
    let order: Vec<&str> = q.on_you.iter().map(|e| e.unit.slug.as_str()).collect();
    assert_eq!(order, ["third-one", "second-one", "first-one"]);
    assert_eq!(q.next().unwrap().unit.slug, "third-one", "never seen wins");

    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn gitignore_is_appended_per_entry() {
    let root = scratch("ignore");
    std::fs::write(root.join(".gitignore"), "target/\n").unwrap();
    Workspace::create(&root).unwrap();

    let body = std::fs::read_to_string(root.join(".gitignore")).unwrap();
    assert!(body.starts_with("target/\n"), "existing lines survive");
    assert!(body.contains("/.uplink/seen.json"));
    assert!(body.contains("/.uplink/sessions/"));
    assert!(
        !body.contains("\n/.uplink/\n"),
        ".uplink/ itself stays tracked — config and schedules live there"
    );

    // Idempotent: opening again adds nothing.
    Workspace::create(&root).unwrap();
    let again = std::fs::read_to_string(root.join(".gitignore")).unwrap();
    assert_eq!(body, again);

    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn another_tools_units_folder_is_not_a_workspace() {
    let root = scratch("marker");
    // What forge's workspace looks like from the outside.
    std::fs::create_dir_all(root.join("units/something")).unwrap();
    std::fs::create_dir_all(root.join(".forge")).unwrap();

    assert!(Workspace::open(&root).is_err(), "units/ alone is not ours");
    assert!(Workspace::discover(root.join("units/something")).is_err());

    // Nor is a bare `.uplink/` — that is what `~/.uplink/` is, and adopting HOME
    // would fill it with units.
    std::fs::create_dir_all(root.join(".uplink")).unwrap();
    std::fs::write(root.join(".uplink/config.toml"), "").unwrap();
    assert!(
        Workspace::open(&root).is_err(),
        ".uplink/ alone is not ours"
    );

    Workspace::create(&root).unwrap();
    assert!(Workspace::open(&root).is_ok(), ".uplink/ is the marker");

    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn a_pinned_unit_is_on_you_only_when_it_asks() {
    let root = scratch("pinned");
    let ws = Workspace::create(&root).unwrap();
    let u = ws.new_unit("Standing").unwrap();
    let u = ws
        .update(&u.slug, |d| d.set_front(uplink_core::unit::PINNED, "true"))
        .unwrap();
    assert!(u.pinned());

    let q = ws.queue(|_| false);
    assert!(q.on_you.is_empty());
    assert_eq!(q.pinned.len(), 1, "idle at its prompt is not your turn");

    ws.add_task(
        &u.slug,
        Actor::You,
        None,
        "review acme/feed#3 — touches order routing",
    )
    .unwrap();
    let q = ws.queue(|_| false);
    assert_eq!(q.on_you.len(), 1);
    assert!(q.pinned.is_empty());

    ws.tick_task(&u.slug, 0).unwrap();
    let u = ws.turn(&u.slug, uplink_core::Phase::Asking).unwrap();
    assert_eq!(ws.queue(|_| true).on_you.len(), 1, "a dialog wants you");
    let u = ws.turn(&u.slug, uplink_core::Phase::Agent).unwrap();
    let q = ws.queue(|_| true);
    assert!(
        q.pinned.len() == 1 && q.pinned[0].working(),
        "a working unit stays in its lane"
    );
    let u = ws.turn(&u.slug, uplink_core::Phase::You).unwrap();
    assert_eq!(ws.queue(|_| true).pinned.len(), 1);

    assert!(matches!(
        ws.close(&u.slug, "done"),
        Err(uplink_core::Error::Pinned(_))
    ));
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn control_becomes_a_pinned_unit_on_its_old_conversation() {
    use uplink_core::{control, session};
    let root = scratch("control");
    let ws = Workspace::create(&root).unwrap();
    std::fs::write(
        root.join(".uplink/control.state.json"),
        r#"{"session":"abc","instructions":"x"}"#,
    )
    .unwrap();

    let u = ws.ensure_control().unwrap();
    assert!(u.pinned());
    assert_eq!(u.session(), Some("abc"));
    assert_eq!(u.workdir(), ws.root(), "control runs in the workspace root");
    assert!(ws.close(control::NAME, "").is_err());

    let name = session::name(ws.space(), control::NAME);
    assert_eq!(
        name,
        control::session(ws.space()),
        "the running session is kept"
    );
    assert_eq!(session::slug_of(ws.space(), &name), Some(control::NAME));

    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn a_closed_unit_frees_its_focus_pin() {
    let root = scratch("week");
    let ws = Workspace::create(&root).unwrap();
    let slugs: Vec<String> = (0..uplink_core::workspace::WEEK_MAX)
        .map(|i| ws.new_unit(&format!("unit {i}")).unwrap().slug)
        .collect();
    for slug in &slugs {
        ws.set_week(slug, true).unwrap();
    }
    let extra = ws.new_unit("one more").unwrap().slug;
    assert!(ws.set_week(&extra, true).is_err());

    ws.close(&slugs[0], "done").unwrap();
    assert!(!ws.week().contains(&slugs[0]));
    ws.set_week(&extra, true).unwrap();
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn a_merge_the_agent_already_ticked_is_not_sent_to_it() {
    let root = scratch("ticked");
    let ws = Workspace::create(&root).unwrap();
    let u = ws.new_unit("Gap").unwrap();
    ws.add_task(&u.slug, Actor::You, None, "merge acme/web#1")
        .unwrap();
    let internal = root.join(".uplink");
    let outbox = internal.join("feedback.state.json");
    let news = format!(
        r#"{{"{}": [{{"key": "acme/web#1", "kind": "merged", "by": null}}]}}"#,
        u.slug
    );
    std::fs::write(
        internal.join("prs.state.json"),
        r#"{"version": 4, "fetched_ms": 0, "prs": {"acme/web#1": {"state": "merged", "title": "", "review": null, "url": "", "merged": "2026-10-01T00:00:00Z"}}}"#,
    )
    .unwrap();
    std::fs::write(&outbox, &news).unwrap();
    let waiting = || {
        std::fs::read_to_string(&outbox)
            .unwrap()
            .contains("acme/web#1")
    };

    ws.note_tick(&u.slug, 0, "uplink-other").unwrap();
    ws.deliver_feedback().unwrap();
    assert!(waiting());

    ws.note_tick(&u.slug, 0, &format!("uplink-{}", u.slug))
        .unwrap();
    ws.deliver_feedback().unwrap();
    assert!(!waiting());
}

#[test]
fn a_slack_message_goes_to_the_open_unit_watching_its_thread_else_the_fallback() {
    let root = scratch("slack-route");
    let ws = Workspace::create(&root).unwrap();
    let slack = ws.ensure_pinned("slack", "Slack", "").unwrap();
    assert!(slack.pinned());
    assert!(ws.ensure_pinned("No Slug", "", "").is_err());
    let u = ws.new_unit("Checkout is slow").unwrap();
    let thread = Subject::Slack {
        channel: "C1".into(),
        thread: "1".into(),
    };
    ws.watch(&u.slug, thread).unwrap();
    let message = |thread: &str| {
        News::Slack(Reply {
            channel: "C1".into(),
            thread: thread.into(),
            ts: "9".into(),
            user: "@alex".into(),
            text: "hi".into(),
            place: "#ops".into(),
            yours: false,
            watched: false,
            link: None,
            earlier: Vec::new(),
            later: Vec::new(),
            missed: None,
        })
    };
    let to = |thread: &str| ws.route(&message(thread), Some("slack")).unwrap();
    assert_eq!(to("1"), std::slice::from_ref(&u.slug));
    assert_eq!(to("2"), ["slack"]);

    ws.close(&u.slug, "done").unwrap();
    assert_eq!(to("1"), ["slack"]);
}

//! The only way to exercise tmux, so it lives as an example rather than a
//! test: `cargo run --example smoke -p uplink-core`. Run it on a new machine to
//! prove the session wiring before trusting the app with it.
//!
//! It stands a shell in for the agent, run as Claude's command so every flag
//! uplink adds lands as a positional argument `bash -c` ignores. What is under
//! test is uplink rather than claude.

use std::sync::Arc;

use uplink_core::agent::Claude;
use uplink_core::{Workspace, session};

fn main() {
    let root = std::env::temp_dir().join("uplink-smoke-ws");
    let _ = std::fs::remove_dir_all(&root);
    let ws = Workspace::create(&root).unwrap();

    // ----- a session uplink drives -----
    let u = ws.new_unit("Smoke test").unwrap();
    // `-c` makes everything after the script a positional arg, so the flags
    // uplink appends are accepted and ignored.
    let plain = Claude::new(
        "bash",
        &["-c".into(), "exec bash --norc".into(), "uplink".into()],
        false,
    );
    say(
        "spawned",
        session::spawn(ws.root(), ws.space(), &u, &plain, false, None, None).unwrap(),
    );
    say("alive", session::alive(ws.space(), &u.slug));
    say("listed", session::list(ws.space()).contains(&u.slug));
    session::send(ws.space(), &u.slug, "echo hello-from-uplink").unwrap();
    std::thread::sleep(std::time::Duration::from_millis(600));
    say(
        "send round-trips",
        session::capture(ws.space(), &u.slug, 20)
            .unwrap()
            .contains("hello-from-uplink"),
    );
    say(
        "spawn is idempotent",
        !session::spawn(ws.root(), ws.space(), &u, &plain, false, None, None).unwrap(),
    );
    println!(
        "  attach → {}",
        session::attach_argv(ws.space(), &u.slug).join(" ")
    );
    session::kill(ws.space(), &u.slug).unwrap();
    say("killed", !session::alive(ws.space(), &u.slug));

    // ----- hooks are written when the agent can load them -----
    let h = ws.new_unit("Hooked").unwrap();
    let hooked = Claude::new(
        "bash",
        &["-c".into(), "sleep 60".into(), "uplink".into()],
        false,
    );
    session::spawn(ws.root(), ws.space(), &h, &hooked, false, None, None).unwrap();
    let settings = Claude::settings_path(ws.root(), &h.slug);
    say("hooks written", settings.exists());
    say(
        "hooks claim the unit",
        std::fs::read_to_string(&settings)
            .unwrap()
            .contains(&format!("turn {} agent", h.slug)),
    );
    session::kill(ws.space(), &h.slug).unwrap();

    // ----- a broken agent is an error, not a silent no-op -----
    let b = ws.new_unit("Broken").unwrap();
    let broken = Claude::new("bash", &["--no-such-flag".into()], false);
    say(
        "instant exit is caught",
        session::spawn(ws.root(), ws.space(), &b, &broken, false, None, None).is_err(),
    );

    // ----- a deferral stops the agent; surfacing brings it back, prompted -----
    let d = ws.new_unit("Deferred").unwrap();
    // Echoes the arguments it was started with, so the resume prompt shows.
    let echo = Claude::new(
        "bash",
        &[
            "-c".into(),
            "echo \"started: $*\"; exec cat".into(),
            "uplink".into(),
        ],
        false,
    );
    let wd = Workspace::open(ws.root())
        .unwrap()
        .with_agent(Arc::new(echo));
    wd.start(&d.slug, None).unwrap();
    say("running before defer", session::alive(ws.space(), &d.slug));
    wd.defer(&d.slug, None, "waiting on the vendor fix")
        .unwrap();
    say(
        "defer stops the agent",
        !session::alive(ws.space(), &d.slug),
    );
    wd.surface(&d.slug).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(600));
    say(
        "surface brings it back",
        session::alive(ws.space(), &d.slug),
    );
    say(
        "…told why it was put down",
        session::capture(ws.space(), &d.slug, 20)
            .unwrap()
            .contains("waiting on the vendor fix"),
    );
    session::kill(ws.space(), &d.slug).unwrap();

    let _ = std::fs::remove_dir_all(&root);
}

fn say(what: &str, ok: bool) {
    println!("{} {what}", if ok { "✓" } else { "✗" });
}

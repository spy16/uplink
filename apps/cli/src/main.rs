//! `uplink`: the core verbs on units, their tasks and their agents, with no
//! UI dependency, so it builds and runs anywhere tmux does. Bare `uplink`
//! prints the board; `uplink attach <slug>` drops you into the agent's tmux
//! session. Configuration lives in `~/.uplink/config.toml`, never here.

mod sample;

use std::io::{IsTerminal, Read};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;

use anyhow::{Result, bail};
use clap::{Parser, Subcommand};
use serde_json::json;
use uplink_api::core::workspace::is_workspace;
use uplink_api::core::{agent, config, session, time};
use uplink_api::{Attach, Host, Lane, Mark, Row, Turn, units::Units};
use uplink_releases::api::{self as releases, Release, Stage, State as StepState};
use uplink_todo::api::{Kind, Priority, Todo};

/// The side bar of a PR card in Slack: something blocks, or only a decision.
const RED: &str = "#E01E5A";
const AMBER: &str = "#ECB22E";

#[derive(Parser)]
#[command(
    name = "uplink",
    version,
    about = "Your agents' work, and what needs you."
)]
struct Cli {
    /// Workspace by name; defaults to the one you are in, then the configured one.
    #[arg(long, short, global = true)]
    workspace: Option<String>,
    /// Workspace by its folder, as agent hooks call it.
    #[arg(long, global = true, hide = true)]
    root: Option<PathBuf>,
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Make a folder a workspace.
    Init {
        path: Option<PathBuf>,
        /// Fill it with made-up work to look around in.
        #[arg(long)]
        sample: bool,
    },
    /// What uplink needs on this machine, and how to get what is missing.
    Doctor,
    /// The slugs of open units, in board order.
    Ls {
        /// Lane by lane, with progress, whose turn and what it waits on.
        #[arg(short, long)]
        long: bool,
    },
    /// A unit: its turn, tasks, PRs and checkouts.
    Show { slug: String },
    /// Open a unit; prints the slug it picked.
    New {
        title: Vec<String>,
        /// What it needs to do, under the title.
        #[arg(short, long, default_value = "")]
        message: String,
    },
    /// A unit's tasks.
    Task {
        #[command(subcommand)]
        cmd: TaskCmd,
    },
    /// Put a unit down until `when` (`2d`, `monday`, `9am`; empty: indefinitely).
    Defer {
        slug: String,
        when: Option<String>,
        #[arg(short, long, default_value = "")]
        message: String,
    },
    /// Bring a deferred unit back now.
    Surface { slug: String },
    /// Pin a unit for this week, or unpin it with --off. Pins end on Monday.
    Week {
        slug: String,
        #[arg(long)]
        off: bool,
    },
    /// Pin a unit so it stands and is never closed, or unpin it with --off.
    Pin {
        slug: String,
        #[arg(long)]
        off: bool,
    },
    /// Close a unit with what came of it.
    Close {
        slug: String,
        #[arg(short, long, default_value = "")]
        message: String,
    },
    /// Bring a closed unit back, open.
    Reopen { slug: String },
    /// Start a unit's agent, resuming its conversation.
    Start { slug: String },
    /// Attach this terminal to a unit's agent.
    Attach { slug: String },
    /// Type text (or stdin) at a unit's agent, or control's as `control`, starting it if it is down.
    Send { slug: String, text: Vec<String> },
    /// The bottom of a unit's agent pane.
    Peek {
        slug: String,
        #[arg(short = 'n', long, default_value_t = 40)]
        lines: u32,
    },
    /// Hand PRs to one reviewer session, or work with reviews.
    Review(ReviewArgs),
    /// Stop a unit's agent. Its conversation can be resumed.
    Kill { slug: String },
    /// A worktree of a repo for a unit, on the unit's branch.
    Checkout {
        slug: String,
        repo: String,
        label: Option<String>,
    },
    /// The workspace's notes.
    Note {
        #[command(subcommand)]
        cmd: NoteCmd,
    },
    #[command(hide = true)]
    Sched {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        _rest: Vec<String>,
    },
    /// What is to be done at a time: by the person, by a unit's agent, or by
    /// uplink running a command. The app does the last two while it is open.
    Todo {
        #[command(subcommand)]
        cmd: TodoCmd,
    },
    /// The release train: what is on its way from a merge to the end of its
    /// monitoring. It only tracks.
    Release {
        #[command(subcommand)]
        cmd: ReleaseCmd,
    },
    /// Hear about something at the unit's prompt: `pr <ref>`, `issue <ref>`,
    /// `run <link>` or `slack <channel> <ts>`. Without one, lists the watches.
    Watch {
        slug: Option<String>,
        kind: Option<String>,
        what: Vec<String>,
    },
    /// Stop hearing about it.
    Unwatch {
        slug: String,
        kind: String,
        what: Vec<String>,
    },
    /// Post to Slack as the bot.
    Slack {
        #[command(subcommand)]
        cmd: SlackCmd,
    },
    /// What an agent hook reports: agent, asking or you.
    #[command(hide = true)]
    Turn { slug: String, phase: String },
    /// What a SessionStart hook reports: control's, or a review's.
    #[command(hide = true)]
    Session {
        #[arg(long)]
        review: Option<String>,
    },
    /// What a hook reports for the session `UPLINK_SESSION` names: agent,
    /// asking or you.
    #[command(hide = true)]
    Hook { phase: String },
}

#[derive(Subcommand)]
enum NoteCmd {
    Ls,
    /// Prints the new note's id and path.
    New {
        title: Vec<String>,
    },
    /// Appends Markdown to a note.
    Add {
        id: String,
        body: Vec<String>,
    },
    /// A note, or one section of it as `id#heading`.
    Read {
        id: String,
    },
    /// Repoints links to notes that moved, in notes and unit files.
    Relink,
}

/// `uplink review <pr>… [-m <note>]` starts a review; the subcommands work
/// with one.
#[derive(clap::Args)]
#[command(args_conflicts_with_subcommands = true)]
struct ReviewArgs {
    #[command(subcommand)]
    cmd: Option<ReviewCmd>,
    /// Links, owner/repo#n, or repo#n, read together by one session.
    prs: Vec<String>,
    /// What the reviewer should know.
    #[arg(short, long, default_value = "")]
    message: String,
}

#[derive(Subcommand)]
enum ReviewCmd {
    Ls,
    /// Hand over a draft of one PR, as JSON on stdin.
    Draft {
        id: String,
        pr: String,
    },
    /// Attach this terminal to a review's session, starting it if it is down.
    Attach {
        id: String,
    },
    /// A PR's draft: verdict, summary and numbered comments.
    Show {
        pr: String,
    },
    /// Publish the draft: changes requested when it fails or a kept comment
    /// blocks, else a comment.
    Submit {
        /// With `--all`, a review id or any PR in it.
        pr: String,
        /// Every drafted PR of the review, each with its own verdict.
        #[arg(long, conflicts_with = "drop")]
        all: bool,
        /// Comments to drop before publishing, by number, as `show` prints
        /// them.
        #[arg(long, value_delimiter = ',')]
        drop: Vec<usize>,
    },
    /// Approve, with the kept comments and without the summary.
    Approve {
        pr: String,
        #[arg(long, value_delimiter = ',')]
        drop: Vec<usize>,
    },
    /// Ask the reviewer for a new draft: on new commits a re-review, else
    /// from the start.
    Again {
        pr: String,
        /// Even when the draft read the PR's head.
        #[arg(long)]
        force: bool,
    },
    /// Ask the reviewer to change the draft.
    Amend {
        pr: String,
        how: Vec<String>,
    },
}

#[derive(Subcommand)]
enum TodoCmd {
    /// By when they are for, then priority.
    Ls,
    /// What was done, told, run and deleted in the last week.
    Log,
    /// Add one; prints its id.
    Add {
        #[arg(required = true)]
        title: Vec<String>,
        #[command(flatten)]
        with: TodoArgs,
    },
    /// Change what is given; an empty time clears it.
    Edit {
        id: u32,
        title: Vec<String>,
        #[command(flatten)]
        with: TodoArgs,
    },
    /// Tick it; one that repeats moves on to its next time.
    Done {
        id: u32,
    },
    /// Put back what was done or deleted.
    Undo {
        id: u32,
    },
    Rm {
        id: u32,
    },
    /// Do an agent's or a command's now, whatever its time.
    Run {
        id: u32,
    },
}

#[derive(Subcommand)]
enum ReleaseCmd {
    /// Those on their way.
    Ls,
    /// Those that left the train this month and the last.
    Log,
    /// One with its steps and checks.
    Show { id: u32 },
    /// Put one on the train; prints its id.
    Add {
        /// What is released: the service, the app.
        name: String,
        /// Its version, if it has one yet.
        version: Option<String>,
        /// A step this one does not have.
        #[arg(long)]
        skip: Vec<String>,
        /// The unit that tracks it; yours without.
        #[arg(long)]
        unit: Option<String>,
        #[command(flatten)]
        with: ReleaseArgs,
    },
    /// Report a step.
    Step {
        id: u32,
        step: String,
        /// running, waiting (on a person), done, failed or skipped.
        #[arg(default_value = "done", value_parser = step_state)]
        state: StepState,
        /// Its PR, tag, run or ticket.
        #[arg(long = "ref")]
        link: Option<String>,
        /// What it waits for, or why it failed.
        #[arg(long)]
        note: Option<String>,
    },
    /// Answer a check.
    Check {
        id: u32,
        #[arg(value_parser = ["ok", "bad"])]
        found: String,
        /// What you saw.
        #[arg(required = true)]
        note: Vec<String>,
    },
    /// Change what is given.
    Edit {
        id: u32,
        #[arg(long)]
        version: Option<String>,
        #[command(flatten)]
        with: ReleaseArgs,
    },
    /// Take it off the train before its monitoring is over: rolled back,
    /// replaced.
    End {
        id: u32,
        #[arg(required = true)]
        why: Vec<String>,
    },
}

#[derive(clap::Args)]
struct ReleaseArgs {
    /// How long to monitor it once it is live: `1h`, `1d`.
    #[arg(long)]
    watch: Option<String>,
    /// What to look at in each check.
    #[arg(long)]
    look: Option<String>,
    /// What changes, in one line; the unit's title without.
    #[arg(long)]
    what: Option<String>,
    /// A PR in it.
    #[arg(long)]
    pr: Vec<String>,
}

/// Times are `5pm`, `tomorrow 9am`, `friday 16:00`, `2h` or RFC 3339.
#[derive(clap::Args)]
struct TodoArgs {
    /// review, answer or do.
    #[arg(long, value_parser = kind)]
    kind: Option<Kind>,
    /// It cannot be done before this; what uplink does, it does then.
    #[arg(long)]
    after: Option<String>,
    /// It is late after this; a day alone means 6pm.
    #[arg(long)]
    before: Option<String>,
    /// high, normal or low.
    #[arg(long, value_parser = priority)]
    priority: Option<Priority>,
    /// Who asked: `@alex`.
    #[arg(long)]
    from: Option<String>,
    /// Where they asked, or what it is about.
    #[arg(long)]
    link: Option<String>,
    /// The unit it belongs to.
    #[arg(long)]
    unit: Option<String>,
    /// Repeat: `friday 5pm`, `weekday 9:30`, `2h until friday` or cron.
    #[arg(long)]
    every: Option<String>,
    /// Tell the unit's agent this at that time. Without --unit, yours.
    #[arg(long)]
    tell: Option<String>,
    /// Run this shell command at that time, in the unit's folder if it has one.
    #[arg(long, conflicts_with = "tell")]
    run: Option<String>,
}

/// Text comes from the arguments, else stdin, and is Markdown. With
/// `--blocks` (a JSON array of Block Kit blocks, or a message object with
/// `blocks` and `attachments`) it is only the notification.
#[derive(Subcommand)]
enum SlackCmd {
    /// Answer a `[slack · …]` message.
    Reply {
        channel: String,
        #[arg(long)]
        thread: Option<String>,
        #[arg(long)]
        blocks: Option<String>,
        text: Vec<String>,
    },
    /// DM the person.
    Notify {
        #[arg(long)]
        blocks: Option<String>,
        text: Vec<String>,
    },
    /// DM the person why a PR under review needs them.
    Pr { pr: String },
}

#[derive(Subcommand)]
enum TaskCmd {
    /// A unit's tasks; without one, the open `@you` tasks of every unit.
    Ls { slug: Option<String> },
    /// `who` is you, agent, or a person's name.
    Add {
        slug: String,
        who: String,
        what: Vec<String>,
        /// urgent, blocked, review, merge or deploy.
        #[arg(long, value_parser = mark)]
        mark: Option<Mark>,
    },
    /// Mark task `n` (1-based) urgent, blocked, review, merge or deploy;
    /// with no mark, clear it.
    Mark {
        slug: String,
        n: usize,
        #[arg(value_parser = mark)]
        mark: Option<Mark>,
    },
    /// Tick task `n` (1-based).
    Done { slug: String, n: usize },
    /// Untick task `n` (1-based).
    Undo { slug: String, n: usize },
}

fn main() {
    if let Err(e) = exec(Cli::parse()) {
        eprintln!("uplink: {e:#}");
        std::process::exit(1);
    }
}

fn exec(cli: Cli) -> Result<()> {
    let cmd = cli.cmd.unwrap_or(Cmd::Ls { long: false });
    if matches!(cmd, Cmd::Doctor) {
        return doctor();
    }
    if let Cmd::Init { path, sample } = &cmd {
        let root = std::path::absolute(path.clone().unwrap_or(std::env::current_dir()?))?;
        if *sample && is_workspace(&root) {
            bail!("{} is a workspace already", root.display());
        }
        Host::init(&root)?;
        if *sample {
            sample::fill(&root)?;
        }
        println!("{}", root.display());
        let known = config::Config::load(None).workspaces();
        if !known.iter().any(|(_, r)| config::same(r, &root)) {
            let base = config::base_path();
            if base.exists() {
                eprintln!(
                    "uplink: add `workspace = \"{}\"` to {} to make it the default",
                    root.display(),
                    base.display()
                );
            } else {
                std::fs::create_dir_all(base.parent().unwrap_or(&root))?;
                std::fs::write(&base, format!("workspace = \"{}\"\n", root.display()))?;
                eprintln!("uplink: wrote {} with it as the default", base.display());
            }
        }
        return Ok(());
    }
    let host = Host::load(Vec::new());
    let name = match &cli.root {
        Some(root) => host
            .at(root)
            .ok_or_else(|| anyhow::anyhow!("no workspace at {}", root.display()))?,
        None => host.resolve(cli.workspace.as_deref())?,
    };
    let units = host.units(&name)?;
    match cmd {
        Cmd::Init { .. } | Cmd::Doctor => unreachable!(),
        Cmd::Ls { long } => ls(&units, long),
        Cmd::Show { slug } => show(&units, &slug)?,
        Cmd::New { title, message } => {
            println!("{}", units.create(&title.join(" "), &message)?)
        }
        Cmd::Task { cmd } => task(&units, cmd)?,
        Cmd::Defer {
            slug,
            when,
            message,
        } => units.defer(&slug, when.as_deref().unwrap_or(""), &message)?,
        Cmd::Surface { slug } => units.surface(&slug)?,
        Cmd::Week { slug, off } => units.week(&slug, !off)?,
        Cmd::Pin { slug, off } => units.pin(&slug, !off)?,
        Cmd::Close { slug, message } => units.close(&slug, &message)?,
        Cmd::Reopen { slug } => units.reopen(&slug)?,
        Cmd::Start { slug } => {
            if !units.start(&slug)? {
                println!("{slug} is already running");
            }
        }
        Cmd::Attach { slug } => attach(units.attach(&slug))?,
        Cmd::Send { slug, text } => units.send(&slug, &message(text)?)?,
        Cmd::Peek { slug, lines } => print!("{}", units.peek(&slug, lines)?),
        Cmd::Kill { slug } => units.kill(&slug)?,
        Cmd::Review(args) => review(&host, &name, args)?,
        Cmd::Checkout { slug, repo, label } => {
            let c = units.checkout(&slug, &repo, label.as_deref())?;
            println!("{}", c.path.display());
        }
        Cmd::Note { cmd } => note(&host, &name, cmd)?,
        Cmd::Sched { .. } => bail!(
            "schedules are todos now: `uplink todo add <title> --after <when>` or `--every <when>`, \
             with `--tell <text> --unit <slug>` or `--run <command>`; `uplink todo ls` has yours"
        ),
        Cmd::Slack { cmd } => slack(&host, &name, cmd)?,
        Cmd::Todo { cmd } => todo(&host, &name, cmd)?,
        Cmd::Release { cmd } => release(&host, &name, cmd)?,
        Cmd::Watch { slug, kind, what } => {
            let ws = host.core(&name)?;
            match (slug, kind) {
                (Some(slug), Some(kind)) => {
                    let subject = ws.subject(&kind, &what)?;
                    if !ws.watch(&slug, subject.clone())? {
                        println!("{slug} already watches {}", subject.label());
                    }
                }
                (slug, _) => {
                    for w in ws.watches().0 {
                        if slug.as_ref().is_none_or(|s| *s == w.unit) {
                            println!("{}\t{}", w.unit, w.subject.label());
                        }
                    }
                }
            }
        }
        Cmd::Unwatch { slug, kind, what } => {
            let ws = host.core(&name)?;
            let subject = ws.subject(&kind, &what)?;
            if !ws.unwatch(&slug, &subject)? {
                println!("{slug} does not watch {}", subject.label());
            }
        }
        Cmd::Turn { slug, phase } => {
            if let Some(id) = hook_session() {
                host.core(&name)?.keep_session(Some(&slug), &id)?;
            }
            units.report(&slug, &phase)?
        }
        Cmd::Hook { phase } => {
            let session = std::env::var(agent::SESSION_ENV)
                .map_err(|_| anyhow::anyhow!("{} is not set", agent::SESSION_ENV))?;
            units.hook(&session, &phase, hook_session().as_deref())?
        }
        Cmd::Session { review } => {
            if let Some(id) = hook_session() {
                let ws = host.core(&name)?;
                match review {
                    Some(r) => ws.keep_review_session(&r, &id)?,
                    None => ws.keep_session(None, &id)?,
                }
            }
        }
    }
    Ok(())
}

/// The conversation id a SessionStart hook hands over on stdin.
fn hook_session() -> Option<String> {
    let mut stdin = std::io::stdin();
    if stdin.is_terminal() {
        return None;
    }
    let mut input = String::new();
    stdin.read_to_string(&mut input).ok()?;
    session::started(&input)
}

fn ls(units: &Units, long: bool) {
    let board = units.board();
    let slug = |r: &Row| r.id.strip_prefix("unit:").unwrap_or(&r.id).to_string();
    let sections = board.sections.iter().filter(|s| s.lane != Lane::Pinned);
    if !long {
        sections
            .flat_map(|s| &s.rows)
            .for_each(|r| println!("{}", slug(r)));
        return;
    }
    let width = board
        .sections
        .iter()
        .flat_map(|s| &s.rows)
        .map(|r| slug(r).len())
        .max()
        .unwrap_or(0);
    for section in sections.filter(|s| !s.rows.is_empty()) {
        println!("{} · {}", section.lane.title(), section.rows.len());
        for row in &section.rows {
            let progress = row
                .progress
                .map(|(d, t)| format!("{d}/{t}"))
                .unwrap_or_default();
            let since = row.since.map(ago).unwrap_or_default();
            let mark = row
                .mark
                .map(|m| format!("!{} ", m.name()))
                .unwrap_or_default();
            println!(
                "{} {:<width$} {:>5}  {:<10} {}  {mark}{}",
                if row.fresh { "*" } else { " " },
                slug(row),
                progress,
                cut(&row.who, 10),
                since,
                row.context
            );
        }
        println!();
    }
}

fn show(units: &Units, slug: &str) -> Result<()> {
    let u = units.unit(slug)?;
    let turn = match &u.turn {
        Turn::Agent => "agent working".to_string(),
        Turn::Asking => "agent asking".to_string(),
        Turn::You => "your turn".to_string(),
        Turn::Waiting(name) => format!("waiting on {name}"),
        Turn::Deferred => "deferred".to_string(),
        Turn::Done => "closed".to_string(),
    };
    println!("{}  ({})", u.title, u.slug);
    println!("{turn} · {}/{}", u.progress.0, u.progress.1);
    if let Some(a) = &u.activity {
        println!("{a}");
    }
    println!();
    print_tasks(&u.tasks);
    if !u.prs.is_empty() {
        println!("\nPRs:");
    }
    for pr in &u.prs {
        let state = pr.state.as_deref().unwrap_or("unknown");
        let title = pr.title.as_deref().unwrap_or("");
        println!("  {}  {state}  {title}", pr.label);
    }
    for c in &units.checkouts(slug) {
        let dirty = if c.dirty { " (dirty)" } else { "" };
        println!(
            "checkout {} @ {}{dirty}  {}",
            c.repo,
            c.branch,
            c.path.display()
        );
    }
    Ok(())
}

fn note(host: &Host, ws: &str, cmd: NoteCmd) -> Result<()> {
    use uplink_notes::api;
    match cmd {
        NoteCmd::Ls => {
            for n in api::list(host, ws)? {
                println!("{:<32} {}", n.id, n.title);
            }
        }
        NoteCmd::New { title } => {
            let n = api::create(host, ws, &title.join(" "), "")?;
            println!("{}\t{}", n.id, n.path.display());
        }
        NoteCmd::Add { id, body } => {
            api::append(host, ws, &id, &body.join(" "))?;
        }
        NoteCmd::Read { id } => print!("{}", api::read(host, ws, &id)?),
        NoteCmd::Relink => println!("{} links repointed", host.core(ws)?.repair_links()?),
    }
    Ok(())
}

/// Fails when something is missing that uplink does not work without.
fn doctor() -> Result<()> {
    use uplink_api::core::doctor::{Standing, look};
    let needs = look();
    for n in &needs {
        let mark = match n.standing {
            Standing::Ok => "✓",
            Standing::Missing => "✗",
            Standing::Optional => "–",
        };
        println!("{mark} {:<16} {}", n.name, n.say);
    }
    match needs
        .iter()
        .filter(|n| n.standing == Standing::Missing)
        .count()
    {
        0 => Ok(()),
        n => bail!("{n} missing"),
    }
}

fn todo(host: &Host, ws: &str, cmd: TodoCmd) -> Result<()> {
    use uplink_todo::api::{self, Owner};
    let now = time::now_ms();
    match cmd {
        TodoCmd::Ls => {
            let mut shown = None;
            for t in api::list(host, ws)? {
                let group = t.group(now);
                if shown.replace(group) != Some(group) {
                    println!("{}", group.title());
                }
                let mark = match t.priority {
                    _ if t.failed => "x",
                    Priority::High => "!",
                    Priority::Normal => "",
                    Priority::Low => "·",
                };
                let what = match t.owner() {
                    Owner::You => t.kind.name(),
                    Owner::Agent => "agent",
                    Owner::System => "system",
                };
                let repeats = t.repeats(now);
                let about = [repeats, t.from.clone(), t.unit.clone(), t.link.clone()];
                let about: Vec<String> = about.into_iter().flatten().collect();
                println!(
                    "{:>4} {mark:<1} {what:<6} {:<44} {:<24} {}",
                    t.id,
                    t.title,
                    t.when(now),
                    about.join("  ")
                );
            }
        }
        TodoCmd::Log => {
            for e in api::log(host, ws)? {
                let last = e.output.lines().last().unwrap_or("");
                println!(
                    "{}  {:>4} {:<8} {:<44} {last}",
                    local(e.at),
                    e.todo.id,
                    e.what.name(),
                    e.todo.title
                );
            }
        }
        TodoCmd::Add { title, with } => {
            let mut todo = Todo {
                title: title.join(" "),
                ..Todo::default()
            };
            with.apply(&mut todo, now)?;
            if todo.tell.is_some() && todo.unit.is_none() {
                let session = std::env::var(agent::SESSION_ENV).unwrap_or_default();
                let own = session::slug_of(host.core(ws)?.space(), &session);
                todo.unit = own.map(str::to_string);
            }
            println!("{}", api::add(host, ws, todo)?);
        }
        TodoCmd::Edit { id, title, with } => api::edit(host, ws, id, |t| {
            if !title.is_empty() {
                t.title = title.join(" ");
            }
            with.apply(t, now)
        })?,
        TodoCmd::Done { id } => api::done(host, ws, id)?,
        TodoCmd::Undo { id } => api::undo(host, ws, id, None)?,
        TodoCmd::Rm { id } => api::remove(host, ws, id)?,
        TodoCmd::Run { id } => {
            if !api::run_now(host, ws, id)? {
                bail!("{id} failed; `uplink todo log` says why");
            }
        }
    }
    Ok(())
}

fn release(host: &Host, ws: &str, cmd: ReleaseCmd) -> Result<()> {
    let now = time::now_ms();
    match cmd {
        ReleaseCmd::Ls => {
            for r in releases::list(host, ws)? {
                let unit = r.unit.as_deref().unwrap_or("-");
                let stands = stands(&r, now);
                println!("{:>4} {:<28} {stands:<40} {unit}", r.id, r.label());
            }
        }
        ReleaseCmd::Log => {
            for r in releases::history(host, ws)? {
                let how = match (&r.dropped, r.watch.checks.last()) {
                    (Some(why), _) => why,
                    (None, last) => last.map_or("", |c| c.note.as_str()),
                };
                let at = local(r.ended.unwrap_or(r.added));
                println!("{at}  {:>4} {:<28} {how}", r.id, r.label());
            }
        }
        ReleaseCmd::Show { id } => {
            let r = releases::get(host, ws, id)?;
            println!("{}  {}", r.label(), r.what);
            println!("{}  {}", stands(&r, now), r.prs.join(" "));
            for s in &r.steps {
                let about: Vec<&str> = [&s.link, &s.note]
                    .into_iter()
                    .filter_map(|o| o.as_deref())
                    .collect();
                let at = s.at.map(local).unwrap_or_default();
                let state = s.state.name();
                println!("  {:<10} {state:<8} {at:<16} {}", s.name, about.join("  "));
            }
            let length = releases::span(r.watch.length);
            println!("  monitoring {length}: {}", r.watch.look);
            for c in &r.watch.checks {
                let found = if c.ok { "ok" } else { "bad" };
                println!("    {}  {found:<3} {}", local(c.at), c.note);
            }
        }
        ReleaseCmd::Add {
            name,
            version,
            skip,
            unit,
            with,
        } => {
            if with.watch.is_none() || with.look.is_none() {
                bail!("say how long to monitor it (--watch 4h) and what to look at (--look)");
            }
            let session = std::env::var(agent::SESSION_ENV).unwrap_or_default();
            let own = session::slug_of(host.core(ws)?.space(), &session);
            let mut r = Release {
                name,
                version: version.unwrap_or_default(),
                unit: unit.or(own.map(str::to_string)),
                ..Release::default()
            };
            with.apply(&mut r, host, ws)?;
            println!("{}", releases::add(host, ws, r, &skip)?);
        }
        ReleaseCmd::Step {
            id,
            step,
            state,
            link,
            note,
        } => {
            let r = releases::change(host, ws, id, |r, live| {
                let step = r.report(&step, state, live, now)?;
                step.link = link.or(step.link.take());
                // What it waited for is over with the state it was for.
                step.note = note;
                Ok(())
            })?;
            println!("{}", stands(&r, now));
        }
        ReleaseCmd::Check { id, found, note } => {
            let r = releases::check(host, ws, id, found == "ok", &note.join(" "))?;
            println!("{}", stands(&r, now));
        }
        ReleaseCmd::Edit { id, version, with } => {
            releases::change(host, ws, id, |r, _| {
                r.version = version.unwrap_or(std::mem::take(&mut r.version));
                with.apply(r, host, ws)
            })?;
        }
        ReleaseCmd::End { id, why } => {
            releases::change(host, ws, id, |r, _| {
                r.dropped = Some(why.join(" "));
                Ok(())
            })?;
        }
    }
    Ok(())
}

/// Where `r` is, in words.
fn stands(r: &Release, now: i64) -> String {
    if r.ended.is_some() {
        return "off the train".into();
    }
    match r.stage() {
        Stage::Bad => "bad check".into(),
        Stage::Step(i) => format!("{} {}", r.steps[i].name, r.steps[i].state.name()),
        Stage::Monitoring => match r.watch.until() {
            Some(at) if at > now => format!("monitoring, {} left", releases::span(at - now)),
            _ => "monitoring, last check due".into(),
        },
    }
}

impl ReleaseArgs {
    fn apply(self, r: &mut Release, host: &Host, ws: &str) -> Result<()> {
        if let Some(raw) = self.watch {
            r.watch.length = releases::length(&raw)?;
        }
        r.watch.look = self.look.unwrap_or(std::mem::take(&mut r.watch.look));
        r.what = self.what.unwrap_or(std::mem::take(&mut r.what));
        for raw in &self.pr {
            let key = releases::pr_key(host, ws, raw)?;
            if !r.prs.contains(&key) {
                r.prs.push(key);
            }
        }
        Ok(())
    }
}

fn step_state(raw: &str) -> Result<StepState, String> {
    StepState::parse(raw).ok_or_else(|| "running, waiting, done, failed or skipped".to_string())
}

impl TodoArgs {
    fn apply(self, todo: &mut Todo, now: i64) -> Result<()> {
        use uplink_todo::api::{deadline, start};
        if let Some(raw) = self.after {
            todo.after = start(&raw, now)?;
        }
        if let Some(raw) = self.before {
            todo.before = deadline(&raw, now)?;
        }
        todo.kind = self.kind.unwrap_or(todo.kind);
        todo.priority = self.priority.unwrap_or(todo.priority);
        todo.from = self.from.or(todo.from.take());
        todo.link = self.link.or(todo.link.take());
        todo.unit = self.unit.or(todo.unit.take());
        todo.tell = self.tell.or(todo.tell.take());
        todo.run = self.run.or(todo.run.take());
        if let Some(raw) = self.every {
            todo.every(&raw, now)?;
        }
        Ok(())
    }
}

/// `2026-10-27 09:30`, in local time.
fn local(ms: i64) -> String {
    let (y, m, d, h, min) = uplink_api::core::time::civil_local(ms);
    format!("{y}-{m:02}-{d:02} {h:02}:{min:02}")
}

fn slack(host: &Host, ws: &str, cmd: SlackCmd) -> Result<()> {
    match cmd {
        SlackCmd::Reply {
            channel,
            thread,
            blocks,
            text,
        } => uplink_slack::reply(
            host,
            &channel,
            thread.as_deref(),
            &message(text)?,
            blocks.as_deref(),
        ),
        SlackCmd::Notify { blocks, text } => {
            uplink_slack::notify(host, &message(text)?, blocks.as_deref())
        }
        SlackCmd::Pr { pr } => notify_pr(host, &uplink_reviews::api::find(host, ws, &pr)?),
    }
}

fn review(host: &Host, ws: &str, args: ReviewArgs) -> Result<()> {
    use uplink_reviews::api;
    match args.cmd {
        None if args.prs.is_empty() => bail!("name a PR, or a subcommand"),
        None => {
            let (r, new) = api::review(host, ws, &args.prs, &args.message)?;
            let what = if new {
                "started"
            } else {
                "already under review"
            };
            println!("{}: {what}", r.id);
        }
        Some(ReviewCmd::Ls) => {
            for r in api::list(host, ws)? {
                let live = if r.live { "live" } else { "asleep" };
                println!("{:<24} {live:<7} {}", r.id, r.title());
                for p in &r.prs {
                    let state = match (p.section(), &p.draft) {
                        (api::Section::Reviewing, _) => "reviewing".to_string(),
                        (api::Section::Submitted, _) => "with the author".to_string(),
                        (api::Section::Draft, Some(d)) if d.blocking() => {
                            format!("draft: needs changes, {} comments", d.kept().count())
                        }
                        (api::Section::Draft, d) => format!(
                            "draft: looks good, {} comments",
                            d.as_ref().map_or(0, |d| d.kept().count())
                        ),
                    };
                    println!("  {:<22} round {}  {state}", api::short(&p.key), p.round);
                }
            }
        }
        Some(ReviewCmd::Draft { id, pr }) => {
            let (key, taken) = api::draft(
                host,
                ws,
                &id,
                &pr,
                &std::io::read_to_string(std::io::stdin())?,
            )?;
            if let api::Taken::Posted(event) = taken {
                println!("{}: posted, {}", api::short(&key), said(event));
            }
            let config = host.config();
            if config.plugins.get(uplink_slack::ID) == Some(&true) && config.reviews.slack {
                let sent = api::find(host, ws, &key).and_then(|p| match p.raised {
                    Some(_) => notify_pr(host, &p),
                    None => Ok(()),
                });
                if let Err(e) = sent {
                    eprintln!("uplink: draft taken; the Slack summary failed: {e:#}");
                }
            }
            // Last: this runs inside the session it stops.
            if matches!(taken, api::Taken::Posted(_)) {
                api::stop(host, ws, &id)?;
            }
        }
        Some(ReviewCmd::Attach { id }) => attach(api::attach(host, ws, &id)?)?,
        Some(ReviewCmd::Show { pr }) => print!("{}", draft_text(&api::find(host, ws, &pr)?)),
        Some(ReviewCmd::Submit { pr, all: true, .. }) => {
            let id = match api::find(host, ws, &pr) {
                Ok(p) => p.review,
                Err(_) => api::get(host, ws, &pr)?.id,
            };
            for (key, blocking) in api::submit_all(host, ws, &id)? {
                let what = if blocking {
                    "changes requested"
                } else {
                    "commented"
                };
                println!("{}: {what}", api::short(&key));
            }
        }
        Some(ReviewCmd::Submit { pr, drop, .. }) => {
            let p = api::find(host, ws, &pr)?;
            let (key, at) = (p.key, p.draft.map(|d| d.at));
            api::drop_comments(host, ws, &key, at.as_deref(), &indexes(&drop))?;
            let blocking = api::submit(host, ws, &key, at.as_deref())?;
            let what = if blocking {
                "changes requested"
            } else {
                "commented"
            };
            println!("{}: {what}", api::short(&key));
        }
        Some(ReviewCmd::Approve { pr, drop }) => {
            let p = api::find(host, ws, &pr)?;
            let (key, at) = (p.key, p.draft.map(|d| d.at));
            api::drop_comments(host, ws, &key, at.as_deref(), &indexes(&drop))?;
            api::approve(host, ws, &key, at.as_deref())?;
            println!("{}: approved", api::short(&key));
        }
        Some(ReviewCmd::Again { pr, force }) => {
            api::again(host, ws, &api::find(host, ws, &pr)?.key, force)?
        }
        Some(ReviewCmd::Amend { pr, how }) => {
            let key = api::find(host, ws, &pr)?.key;
            api::amend(host, ws, &key, &message(how)?)?;
        }
    }
    Ok(())
}

/// What `uplink review show` prints: the verdict and size first, so the
/// first lines say whether to read on.
fn draft_text(p: &uplink_reviews::api::PrView) -> String {
    let checks = p
        .checks
        .as_ref()
        .map_or("no checks".to_string(), |c| format!("checks {c}"));
    let mut out = format!(
        "{}  {}\nround {} · {} · {checks} · {} unresolved\n",
        p.key,
        p.title,
        p.round,
        p.size(),
        p.unresolved
    );
    let Some(d) = &p.draft else {
        out.push_str("\nNo draft yet.\n");
        return out;
    };
    let stale = if p.stale() {
        " (new commits since)"
    } else {
        ""
    };
    if let Some(why) = &p.raised {
        out.push_str(&format!("needs you: {why}\n"));
    }
    out.push_str(&format!(
        "{} · {}{stale}\nmerge: {} · {}\n\n{}\n\nSummary:\n{}\n",
        d.kinds.join(", "),
        if d.blocking() {
            "needs changes"
        } else {
            "looks good"
        },
        d.merge,
        d.merge_why.trim(),
        d.overview.trim(),
        d.summary.trim()
    ));
    for (i, c) in d.comments.iter().enumerate() {
        out.push_str(&format!(
            "\n{}. [{}]{} {}:{}\n   {}\n",
            i + 1,
            c.severity,
            if c.dropped { " dropped" } else { "" },
            c.path,
            c.line,
            c.body.trim().replace('\n', "\n   ")
        ));
    }
    out
}

/// DMs the person a card for a PR under review: why it needs them, and enough
/// to open it. The fallback text names the PR in full, so control knows what
/// a reply in the thread is about.
fn notify_pr(host: &Host, p: &uplink_reviews::api::PrView) -> Result<()> {
    let short = uplink_reviews::api::short(&p.key);
    let why = p
        .raised
        .as_deref()
        .unwrap_or("its draft waits for you to submit");
    let (blocking, nits) = p.draft.as_ref().map_or((0, 0), |d| {
        let blocking = d.kept().filter(|c| c.severity == "blocking").count();
        (blocking, d.kept().count() - blocking)
    });
    let failing = blocking > 0 || p.draft.as_ref().is_some_and(|d| d.fails);
    let kinds = p
        .draft
        .as_ref()
        .map_or(String::new(), |d| d.kinds.join(", "));
    let repo = p.key.split('#').next().unwrap_or_default();
    let field =
        |name: &str, value: &str| json!({"type": "mrkdwn", "text": format!("*{name}*\n{value}")});
    let message = json!({
        "blocks": [{"type": "header", "text": {"type": "plain_text", "text": format!("🙋 {short} needs you")}}],
        "attachments": [{
            "color": if failing { RED } else { AMBER },
            "blocks": [
                {"type": "section", "text": {"type": "mrkdwn", "text": why}},
                {"type": "section", "fields": [
                    field("Repo", repo),
                    field("Author", &p.author),
                    field("Type", &kinds),
                    field("Findings", &format!("🛑 {blocking} blocking · 💬 {nits} nits")),
                ]},
                {"type": "context", "elements": [{"type": "mrkdwn",
                    "text": format!("<{}|Open on GitHub> · round {} · review `{}`", p.url, p.round, p.review)}]},
            ],
        }],
    });
    let text = format!(
        "{short} needs you: {why}\n`{}` · review `{}`",
        p.key, p.review
    );
    uplink_slack::notify(host, &text, Some(&message.to_string()))
}

/// What posting a review as `event` did.
fn said(event: &str) -> &'static str {
    match event {
        "APPROVE" => "approved",
        "REQUEST_CHANGES" => "changes requested",
        _ => "commented",
    }
}

/// `--drop 2,5` as the draft's indexes.
fn indexes(numbers: &[usize]) -> Vec<usize> {
    numbers.iter().filter_map(|n| n.checked_sub(1)).collect()
}

/// Replaces this process with `a`'s terminal.
fn attach(a: Attach) -> Result<()> {
    let Some((program, args)) = a.argv.split_first() else {
        bail!("nothing to attach to");
    };
    let err = std::process::Command::new(program)
        .args(args)
        .envs(a.env)
        .exec();
    Err(err.into())
}

/// The words given, else all of stdin.
fn message(words: Vec<String>) -> Result<String> {
    let text = if words.is_empty() {
        std::io::read_to_string(std::io::stdin())?
    } else {
        words.join(" ")
    };
    let text = text.trim();
    if text.is_empty() {
        bail!("nothing to send");
    }
    Ok(text.to_string())
}

fn task(units: &Units, cmd: TaskCmd) -> Result<()> {
    match cmd {
        TaskCmd::Ls { slug: Some(slug) } => print_tasks(&units.unit(&slug)?.tasks),
        TaskCmd::Ls { slug: None } => {
            let mut shown = None;
            for a in units.asks() {
                if shown.replace(a.ask) != Some(a.ask) {
                    println!("{}", a.ask.title());
                }
                println!("  {} {}  {}", a.slug, a.index + 1, a.what);
            }
        }
        TaskCmd::Add {
            slug,
            who,
            what,
            mark,
        } => units.add_task(&slug, &who, mark, &what.join(" "))?,
        TaskCmd::Mark { slug, n, mark } => units.mark_task(&slug, index(n)?, mark)?,
        TaskCmd::Done { slug, n } => {
            units.set_done(&slug, index(n)?, true)?;
            if let Ok(session) = std::env::var(agent::SESSION_ENV) {
                units.note_tick(&slug, index(n)?, &session)?;
            }
        }
        TaskCmd::Undo { slug, n } => units.set_done(&slug, index(n)?, false)?,
    }
    Ok(())
}

fn print_tasks(tasks: &[uplink_api::TaskView]) {
    for t in tasks {
        let mark = if t.done { "x" } else { " " };
        let kind = t
            .mark
            .map(|m| format!("!{} ", m.name()))
            .unwrap_or_default();
        println!("{:>2}. [{mark}] @{} {kind}{}", t.index + 1, t.who, t.what);
    }
}

fn kind(raw: &str) -> Result<Kind, String> {
    Kind::parse(raw).ok_or_else(|| "not one of review, answer, do".into())
}

fn priority(raw: &str) -> Result<Priority, String> {
    Priority::parse(raw).ok_or_else(|| "not one of high, normal, low".into())
}

fn mark(raw: &str) -> Result<Mark, String> {
    Mark::parse(raw).ok_or_else(|| {
        let all: Vec<&str> = Mark::ALL.iter().map(Mark::name).collect();
        format!("not one of {}", all.join(", "))
    })
}

fn index(n: usize) -> Result<usize> {
    if n == 0 {
        bail!("tasks are numbered from 1");
    }
    Ok(n - 1)
}

fn cut(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max - 1).collect();
    out.push('…');
    out
}

/// `4m`, `2h`, `3d`; `in 2d` for a time ahead.
fn ago(ms: i64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let (secs, ahead) = ((now - ms).abs() / 1000, ms > now);
    // A time ahead rounds up, so a deferral of 2d reads "in 2d", not "in 1d".
    let per = |unit: i64| {
        if ahead {
            (secs + unit - 1) / unit
        } else {
            secs / unit
        }
    };
    let span = match secs {
        s if s < 60 => format!("{s}s"),
        s if s < 3600 => format!("{}m", per(60)),
        s if s < 86_400 => format!("{}h", per(3600)),
        _ => format!("{}d", per(86_400)),
    };
    if ahead { format!("in {span}") } else { span }
}

//! The Socket Mode connection. A message in a thread a unit watches goes to
//! that unit, whoever wrote it. Any other tag of the person or the bot, and any
//! other DM to the bot, goes to `[slack] unit`. Without one, control hears the
//! person alone, and anyone else who tags the bot gets a 🤐.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use slack_morphism::prelude::*;
use tokio::sync::Notify;
use uplink_api::core::control;
use uplink_api::core::feedback::{News, Reply};
use uplink_api::core::watch::Subject;
use uplink_api::core::workspace::INTERNAL;
use uplink_api::{Event, Host};

use crate::missed::{self, Memory};
use crate::{ID, Keys, LINK, Link, client};

// ===== constants =====

/// What was heard last, in `.uplink/`. This machine's own.
const MEMORY: &str = "slack.state.json";
const RETRY: Duration = Duration::from_secs(30);
/// Earlier thread messages handed over with a message.
const CONTEXT: usize = 30;
const REPLIES_LIMIT: u16 = 200;
const ACK: &str = "eyes";
const FAILED: &str = "x";
const REFUSED: &str = "zipper_mouth_face";
const TITLE: &str = "Slack";
const BRIEF: &str = "Watches Slack for the person: every tag of them or the bot, and every DM to the bot, \
                     that no unit watches the thread of. Follow the `uplink-slack` skill.";

// ===== public API =====

/// Connects on a thread of its own and returns. Without keys or a workspace
/// it says why and does nothing.
pub fn start(host: Arc<Host>) {
    let Some((workspace, ws)) = host.each().next() else {
        return eprintln!("uplink: slack: no workspace to send to");
    };
    let (workspace, root) = (workspace.to_string(), ws.root().to_path_buf());
    let keys = match Keys::of(&host) {
        Ok(keys) => keys,
        Err(e) => {
            set(&host, &workspace, Link::Down("not set up".into()));
            return eprintln!("uplink: slack: {e:#}");
        }
    };
    set(&host, &workspace, Link::Connecting);
    let unit = host.config().slack.as_ref().and_then(|s| s.unit.clone());
    let state = State {
        host,
        workspace,
        unit,
        keys,
        memory: Arc::new(Mutex::new(Memory::read(root.join(INTERNAL).join(MEMORY)))),
        hello: Arc::default(),
        names: Arc::default(),
    };
    if let Err(e) = state.fallback() {
        eprintln!("uplink: slack: {e:#}");
    }
    let spawned = std::thread::Builder::new()
        .name("uplink-slack".into())
        .spawn(move || {
            match tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt.block_on(listen(state)),
                Err(e) => eprintln!("uplink: slack: {e}"),
            }
        });
    if let Err(e) = spawned {
        eprintln!("uplink: slack: {e}");
    }
}

// ===== private =====

/// Says how the connection is, when that is news.
fn set(host: &Host, workspace: &str, link: Link) {
    let was = std::mem::replace(
        &mut *LINK.lock().unwrap_or_else(|e| e.into_inner()),
        (workspace.to_string(), link.clone()),
    );
    if was.1 != link {
        host.publish(Event::Plugin {
            workspace: workspace.to_string(),
            plugin: ID,
        });
    }
}

#[derive(Clone)]
pub(crate) struct State {
    host: Arc<Host>,
    pub(crate) workspace: String,
    /// `[slack] unit`.
    unit: Option<String>,
    pub(crate) keys: Keys,
    memory: Arc<Mutex<Memory>>,
    /// Told of each new connection.
    pub(crate) hello: Arc<Notify>,
    /// `@name` for a user id, `#name` for a channel id.
    names: Arc<Mutex<HashMap<String, String>>>,
}

pub(crate) struct Message {
    pub user: String,
    pub channel: String,
    pub ts: String,
    pub thread: Option<String>,
    pub text: String,
    pub dm: bool,
    /// It tags the bot, or is a DM to it.
    pub to_bot: bool,
    /// When it was sent, when uplink was not there to hear it.
    pub missed: Option<i64>,
}

#[derive(Debug, PartialEq)]
enum Verdict {
    Take,
    Refuse,
    Skip,
}

async fn listen(state: State) {
    let client = match client() {
        Ok(c) => Arc::new(c),
        Err(e) => return eprintln!("uplink: slack: {e:#}"),
    };
    let app = state.keys.app.clone();
    let env = SlackClientEventsListenerEnvironment::new(client.clone());
    let env = Arc::new(env.with_user_state(state.clone()));
    let callbacks = SlackSocketModeListenerCallbacks::new()
        .with_hello_events(|_, _, states| on_hello(states))
        .with_push_events(on_push);
    let config = SlackClientSocketModeConfig::new().with_max_connections_count(1);
    let listener = SlackClientSocketModeListener::new(&config, env, callbacks);
    while let Err(e) = listener.listen_for(&app).await {
        eprintln!("uplink: slack: connecting: {e}");
        state.link(Link::Down("cannot connect".into()));
        tokio::time::sleep(RETRY).await;
    }
    // `serve` would take the app's SIGTERM for itself.
    listener.start().await;
    missed::keep(&state, &client).await;
}

async fn on_hello(states: SlackClientEventsUserState) {
    if let Some(state) = states.read().await.get_user_state::<State>() {
        state.hello.notify_one();
    }
}

async fn on_push(
    event: SlackPushEventCallback,
    client: Arc<SlackHyperClient>,
    states: SlackClientEventsUserState,
) -> UserCallbackResult<()> {
    let Some(state) = states.read().await.get_user_state::<State>().cloned() else {
        return Ok(());
    };
    let bot = event
        .authorizations
        .iter()
        .flatten()
        .find(|a| a.is_bot == Some(true))
        .map(|a| a.user_id.0.clone());
    let message = match event.event {
        SlackEventCallbackBody::AppMention(m) => Message {
            user: m.user.0,
            dm: m.channel.0.starts_with('D'),
            channel: m.channel.0,
            ts: m.origin.ts.0,
            thread: m.origin.thread_ts.map(|t| t.0),
            text: text(m.content),
            to_bot: true,
            missed: None,
        },
        SlackEventCallbackBody::Message(m)
            if m.sender.bot_id.is_none()
                && matches!(
                    m.subtype,
                    None | Some(
                        SlackMessageEventType::FileShare | SlackMessageEventType::ThreadBroadcast
                    )
                ) =>
        {
            let (Some(user), Some(channel)) = (m.sender.user, m.origin.channel) else {
                return Ok(());
            };
            let dm = m.origin.channel_type.is_some_and(|t| t.0 == "im");
            let text = m.content.map(text).unwrap_or_default();
            Message {
                user: user.0,
                channel: channel.0,
                ts: m.origin.ts.0,
                thread: m.origin.thread_ts.map(|t| t.0),
                to_bot: dm || bot.is_some_and(|b| users(&text).contains(&b)),
                text,
                dm,
                missed: None,
            }
        }
        _ => return Ok(()),
    };
    // The ack goes when this returns; a late one makes Slack send it again.
    tokio::spawn(async move { handle(&state, &client, message).await });
    Ok(())
}

pub(crate) async fn handle(state: &State, client: &SlackHyperClient, m: Message) {
    let watched = m
        .thread
        .as_ref()
        .is_some_and(|t| state.watched(&m.channel, t));
    let verdict = m.verdict(&state.keys.owner, watched, state.unit.is_some());
    let id = format!("{} {}", m.channel, m.ts);
    if verdict == Verdict::Skip || state.memory().seen(&id) {
        return;
    }
    if verdict == Verdict::Refuse {
        // Hours later it would only puzzle them.
        if m.missed.is_some() {
            return;
        }
        return react(state, client, &m, REFUSED).await;
    }
    let reply = compose(state, client, &m, watched).await;
    let routed = {
        let state = state.clone();
        tokio::task::spawn_blocking(move || state.route(reply)).await
    };
    let mark = match routed.map_err(anyhow::Error::from).flatten() {
        Ok(()) => ACK,
        Err(e) => {
            eprintln!("uplink: slack: routing {} {}: {e:#}", m.channel, m.ts);
            FAILED
        }
    };
    if m.to_bot && m.user == state.keys.owner {
        react(state, client, &m, mark).await;
    }
}

/// The message as its unit reads it, with the thread before it unless the unit
/// watches that.
async fn compose(state: &State, client: &SlackHyperClient, m: &Message, watched: bool) -> Reply {
    let yours = m.to_bot && m.user == state.keys.owner;
    // Of one that waited, what came after counts too: it may be answered.
    let late = m.missed.is_some();
    let (earlier, later) = match m.thread.as_ref().or(late.then_some(&m.ts)) {
        Some(t) if !watched => thread(state, client, &m.channel, t, &m.ts).await,
        _ => Default::default(),
    };
    let later = if late { later } else { Vec::new() };
    let mut ids: BTreeSet<String> = users(&m.text).into_iter().collect();
    ids.insert(m.user.clone());
    for (user, text) in earlier.iter().chain(&later) {
        ids.insert(user.clone());
        ids.extend(users(text));
    }
    if !m.dm {
        ids.insert(m.channel.clone());
    }
    let mut names = state.resolve(client, ids).await;
    if let Some(name) = names.get_mut(&state.keys.owner) {
        name.push_str(" (the person)");
    }
    let name = |id: &String| names.get(id).unwrap_or(id).clone();
    let said = |lines: &[(String, String)]| -> Vec<(String, String)> {
        let line = |(user, text): &(String, String)| (name(user), render(text, &names));
        lines.iter().map(line).collect()
    };
    Reply {
        user: name(&m.user),
        text: render(&m.text, &names),
        place: match m.dm {
            true => "DM".into(),
            false => name(&m.channel),
        },
        yours,
        watched,
        link: permalink(state, client, m).await,
        earlier: said(&earlier),
        later: said(&later),
        missed: m.missed,
        thread: match &m.thread {
            Some(t) => t.clone(),
            None if m.dm && yours => String::new(),
            None => m.ts.clone(),
        },
        channel: m.channel.clone(),
        ts: m.ts.clone(),
    }
}

async fn permalink(state: &State, client: &SlackHyperClient, m: &Message) -> Option<String> {
    let req = SlackApiChatGetPermalinkRequest::new(
        SlackChannelId(m.channel.clone()),
        SlackTs(m.ts.clone()),
    );
    let link = client
        .open_session(&state.keys.bot)
        .chat_get_permalink(&req)
        .await;
    Some(link.ok()?.permalink.to_string())
}

/// The last `CONTEXT` messages of a thread before `at`, and the first after it,
/// as (user, text).
async fn thread(
    state: &State,
    client: &SlackHyperClient,
    channel: &str,
    thread: &str,
    at: &str,
) -> (Vec<(String, String)>, Vec<(String, String)>) {
    let req = SlackApiConversationsRepliesRequest::new(
        SlackChannelId(channel.to_string()),
        SlackTs(thread.to_string()),
    )
    .with_limit(REPLIES_LIMIT);
    let messages = match client
        .open_session(&state.keys.bot)
        .conversations_replies(&req)
        .await
    {
        Ok(r) => r.messages,
        Err(e) => {
            eprintln!("uplink: slack: reading the thread: {e}");
            return Default::default();
        }
    };
    let said = |h: SlackHistoryMessage| Some((h.sender.user?.0, h.content.text?));
    let (earlier, rest): (Vec<_>, Vec<_>) = messages
        .into_iter()
        .filter(|h| h.origin.ts.0 != at)
        .partition(|h| h.origin.ts.0.as_str() < at);
    let mut earlier: Vec<_> = earlier.into_iter().filter_map(said).collect();
    earlier.drain(..earlier.len().saturating_sub(CONTEXT));
    (
        earlier,
        rest.into_iter().filter_map(said).take(CONTEXT).collect(),
    )
}

async fn react(state: &State, client: &SlackHyperClient, m: &Message, name: &str) {
    let req = SlackApiReactionsAddRequest::new(
        SlackChannelId(m.channel.clone()),
        SlackReactionName(name.to_string()),
        SlackTs(m.ts.clone()),
    );
    if let Err(e) = client
        .open_session(&state.keys.bot)
        .reactions_add(&req)
        .await
    {
        eprintln!("uplink: slack: reacting {name}: {e}");
    }
}

/// What it says, and that it came with files, which only Slack shows.
pub(crate) fn text(content: SlackMessageContent) -> String {
    let mut text = content.text.unwrap_or_default();
    match content.files.map_or(0, |f| f.len()) {
        0 => {}
        1 => text.push_str(" (1 file attached)"),
        n => text.push_str(&format!(" ({n} files attached)")),
    }
    text
}

impl Message {
    /// `watched`: a unit watches its thread. `unit`: `[slack] unit` is set.
    fn verdict(&self, owner: &str, watched: bool, unit: bool) -> Verdict {
        let yours = self.user == owner;
        let tags = !yours && users(&self.text).iter().any(|u| u == owner);
        match () {
            _ if watched => Verdict::Take,
            _ if self.to_bot && (yours || unit) => Verdict::Take,
            _ if tags && unit => Verdict::Take,
            _ if self.to_bot => Verdict::Refuse,
            _ => Verdict::Skip,
        }
    }
}

impl State {
    fn watched(&self, channel: &str, thread: &str) -> bool {
        self.host
            .core(&self.workspace)
            .is_ok_and(|w| !w.thread_units(channel, thread).is_empty())
    }

    pub(crate) fn memory(&self) -> MutexGuard<'_, Memory> {
        self.memory.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn link(&self, link: Link) {
        set(&self.host, &self.workspace, link);
    }

    /// Every thread a unit watches, as (channel, thread).
    pub(crate) fn watched_threads(&self) -> Vec<(String, String)> {
        let Ok(ws) = self.host.core(&self.workspace) else {
            return Vec::new();
        };
        let watches = ws.watches().0.into_iter().map(|w| w.subject);
        watches
            .filter_map(|s| match s {
                Subject::Slack { channel, thread } => Some((channel, thread)),
                _ => None,
            })
            .collect()
    }

    /// The unit for what no unit watches, made if there is none.
    fn fallback(&self) -> anyhow::Result<String> {
        let ws = self.host.core(&self.workspace)?;
        let unit = match self.unit.as_deref() {
            Some(slug) if slug != control::NAME => ws.ensure_pinned(slug, TITLE, BRIEF)?,
            _ => ws.ensure_control()?,
        };
        Ok(unit.slug)
    }

    /// Puts `reply` in its unit's outbox, and on the bus.
    fn route(&self, reply: Reply) -> anyhow::Result<()> {
        let fallback = self.fallback()?;
        self.host
            .core(&self.workspace)?
            .route(&News::Slack(reply.clone()), Some(&fallback))?;
        self.host.publish(Event::Slack {
            workspace: self.workspace.clone(),
            reply,
        });
        Ok(())
    }

    /// Names for user (`U…`, `W…`) and channel (`C…`, `G…`) ids, asking Slack
    /// once per id. An id Slack does not answer for stays out.
    async fn resolve(
        &self,
        client: &SlackHyperClient,
        ids: BTreeSet<String>,
    ) -> HashMap<String, String> {
        let known = self.names.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let session = client.open_session(&self.keys.bot);
        let mut out = HashMap::new();
        for id in ids {
            let name = match known.get(&id) {
                Some(name) => Some(name.clone()),
                None if id.starts_with(['C', 'G']) => session
                    .conversations_info(&SlackApiConversationsInfoRequest::new(SlackChannelId(
                        id.clone(),
                    )))
                    .await
                    .ok()
                    .and_then(|r| r.channel.name)
                    .map(|n| format!("#{n}")),
                None => session
                    .users_info(&SlackApiUsersInfoRequest::new(SlackUserId(id.clone())))
                    .await
                    .ok()
                    .and_then(|r| {
                        let p = r.user.profile;
                        let profile = p.map(|p| [p.display_name, p.real_name]);
                        profile
                            .into_iter()
                            .flatten()
                            .chain([r.user.name])
                            .flatten()
                            .find(|n| !n.is_empty())
                    })
                    .map(|n| format!("@{n}")),
            };
            if let Some(name) = name {
                out.insert(id, name);
            }
        }
        self.names
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .extend(out.clone());
        out
    }
}

/// The user ids in Slack's `<@U…>` and `<@U…|label>` tokens.
pub(crate) fn users(text: &str) -> Vec<String> {
    tokens(text)
        .filter_map(|t| t.strip_prefix('@'))
        .map(|t| t.split('|').next().unwrap_or(t).to_string())
        .collect()
}

/// `text` with user and channel tokens as `@name` and `#name`. Links and
/// unknown ids stay as Slack wrote them.
fn render(text: &str, names: &HashMap<String, String>) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(open) = rest.find('<') {
        let Some(len) = rest[open..].find('>') else {
            break;
        };
        out.push_str(&rest[..open]);
        let token = &rest[open + 1..open + len];
        let (id, label) = token.split_once('|').unwrap_or((token, ""));
        let name = id
            .strip_prefix(['@', '#'])
            .and_then(|id| names.get(id).cloned())
            .or_else(|| (id.starts_with('#') && !label.is_empty()).then(|| format!("#{label}")));
        match name {
            Some(name) => out.push_str(&name),
            None => out.push_str(&rest[open..=open + len]),
        }
        rest = &rest[open + len + 1..];
    }
    out.push_str(rest);
    out
}

fn tokens(text: &str) -> impl Iterator<Item = &str> {
    text.split('<')
        .skip(1)
        .filter_map(|s| s.split_once('>').map(|(t, _)| t))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slack_tokens_read_as_names() {
        let names = HashMap::from([
            ("U1".to_string(), "@alex".to_string()),
            ("C9".to_string(), "#ops".to_string()),
        ]);
        let text = "<@U1> see <#C9> and <#C7|infra>, ask <@U2|bob>: <https://x.io|x>";
        assert_eq!(users(text), ["U1", "U2"]);
        assert_eq!(
            render(text, &names),
            "@alex see #ops and #infra, ask <@U2|bob>: <https://x.io|x>"
        );
        assert_eq!(render("a < b", &names), "a < b");
    }

    #[test]
    fn tags_go_to_the_slack_unit_and_watched_threads_to_their_own() {
        const ME: &str = "U1";
        let m = |user: &str, text: &str, to_bot| Message {
            user: user.into(),
            channel: "C1".into(),
            ts: "2".into(),
            thread: Some("1".into()),
            text: text.into(),
            dm: false,
            to_bot,
            missed: None,
        };
        let watched = m("U2", "done", false);
        assert_eq!(watched.verdict(ME, true, false), Verdict::Take);
        assert_eq!(watched.verdict(ME, false, true), Verdict::Skip);

        let tag = m("U2", "<@U1> is this done?", false);
        assert_eq!(tag.verdict(ME, false, true), Verdict::Take);
        assert_eq!(tag.verdict(ME, false, false), Verdict::Skip);

        let theirs = m("U2", "<@B1> hi", true);
        assert_eq!(theirs.verdict(ME, false, true), Verdict::Take);
        assert_eq!(theirs.verdict(ME, false, false), Verdict::Refuse);

        let mine = m(ME, "<@B1> hi", true);
        assert_eq!(mine.verdict(ME, false, false), Verdict::Take);
        assert_eq!(
            m(ME, "note to <@U1>", false).verdict(ME, false, true),
            Verdict::Skip
        );
    }
}

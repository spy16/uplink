//! The Socket Mode connection: the person's mentions and DMs go to the
//! default workspace's control, with the thread they sit in and the command
//! that answers them. Anyone else gets a 🤐 and nothing more. A message in a
//! thread a unit watches goes on the bus, and to that unit, whoever wrote it.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use slack_morphism::prelude::*;
use uplink_api::core::control::Source;
use uplink_api::core::feedback::{News, Reply};
use uplink_api::{Event, Host};

use crate::{Keys, client};

// ===== constants =====

/// Socket Mode sends an event again when the ack is late or a connection
/// drops; the last few ids catch those.
const SEEN: usize = 256;
const RETRY: Duration = Duration::from_secs(30);
/// Earlier thread messages handed to control with a message.
const CONTEXT: usize = 30;
const REPLIES_LIMIT: u16 = 200;
const ACK: &str = "eyes";
const FAILED: &str = "x";
const REFUSED: &str = "zipper_mouth_face";

// ===== public API =====

/// Connects on a thread of its own and returns. Without keys or a workspace
/// it says why and does nothing.
pub fn start(host: Arc<Host>) {
    let keys = match Keys::of(&host) {
        Ok(keys) => keys,
        Err(e) => return eprintln!("uplink: slack: {e:#}"),
    };
    let Some(workspace) = host.each().next().map(|(name, _)| name.to_string()) else {
        return eprintln!("uplink: slack: no workspace to send to");
    };
    let state = State {
        host,
        workspace,
        keys,
        seen: Arc::default(),
        names: Arc::default(),
        telling: Arc::default(),
    };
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

#[derive(Clone)]
struct State {
    host: Arc<Host>,
    workspace: String,
    keys: Keys,
    seen: Arc<Mutex<VecDeque<String>>>,
    /// `@name` for a user id, `#name` for a channel id.
    names: Arc<Mutex<HashMap<String, String>>>,
    /// Control's prompt takes one paste at a time.
    telling: Arc<Mutex<()>>,
}

/// A mention or a DM, as both arrive.
struct Message {
    user: String,
    channel: String,
    ts: String,
    thread: Option<String>,
    text: String,
    dm: bool,
}

async fn listen(state: State) {
    let client = match client() {
        Ok(c) => Arc::new(c),
        Err(e) => return eprintln!("uplink: slack: {e:#}"),
    };
    let app = state.keys.app.clone();
    let env = Arc::new(SlackClientEventsListenerEnvironment::new(client).with_user_state(state));
    let callbacks = SlackSocketModeListenerCallbacks::new().with_push_events(on_push);
    let config = SlackClientSocketModeConfig::new().with_max_connections_count(1);
    let listener = SlackClientSocketModeListener::new(&config, env, callbacks);
    while let Err(e) = listener.listen_for(&app).await {
        eprintln!("uplink: slack: connecting: {e}");
        tokio::time::sleep(RETRY).await;
    }
    // `serve` would take the app's SIGTERM for itself.
    listener.start().await;
    std::future::pending::<()>().await;
}

async fn on_push(
    event: SlackPushEventCallback,
    client: Arc<SlackHyperClient>,
    states: SlackClientEventsUserState,
) -> UserCallbackResult<()> {
    let Some(state) = states.read().await.get_user_state::<State>().cloned() else {
        return Ok(());
    };
    if state.seen(&event.event_id.0) {
        return Ok(());
    }
    if let SlackEventCallbackBody::Message(m) = &event.event
        && m.subtype.is_none()
        && m.sender.bot_id.is_none()
        && let (Some(user), Some(channel), Some(thread)) =
            (&m.sender.user, &m.origin.channel, &m.origin.thread_ts)
        && state.watched(&channel.0, &thread.0)
    {
        let m = Message {
            user: user.0.clone(),
            channel: channel.0.clone(),
            ts: m.origin.ts.0.clone(),
            thread: Some(thread.0.clone()),
            text: m
                .content
                .as_ref()
                .and_then(|c| c.text.clone())
                .unwrap_or_default(),
            dm: false,
        };
        tokio::spawn(async move { publish(&state, &client, m).await });
        return Ok(());
    }
    let message = match event.event {
        SlackEventCallbackBody::AppMention(m)
            if !m.channel.0.starts_with('D')
                && !m
                    .origin
                    .thread_ts
                    .as_ref()
                    .is_some_and(|t| state.watched(&m.channel.0, &t.0)) =>
        {
            Message {
                user: m.user.0,
                channel: m.channel.0,
                ts: m.origin.ts.0,
                thread: m.origin.thread_ts.map(|t| t.0),
                text: m.content.text.unwrap_or_default(),
                dm: false,
            }
        }
        SlackEventCallbackBody::Message(m)
            if m.subtype.is_none()
                && m.sender.bot_id.is_none()
                && m.origin.channel_type.as_ref().is_some_and(|t| t.0 == "im") =>
        {
            let (Some(user), Some(channel)) = (m.sender.user, m.origin.channel) else {
                return Ok(());
            };
            Message {
                user: user.0,
                channel: channel.0,
                ts: m.origin.ts.0,
                thread: m.origin.thread_ts.map(|t| t.0),
                text: m.content.and_then(|c| c.text).unwrap_or_default(),
                dm: true,
            }
        }
        _ => return Ok(()),
    };
    // The ack goes when this returns; a late one makes Slack send it again.
    tokio::spawn(async move { handle(&state, &client, message).await });
    Ok(())
}

async fn handle(state: &State, client: &SlackHyperClient, m: Message) {
    if m.user != state.keys.owner {
        return react(state, client, &m, REFUSED).await;
    }
    let (body, from) = compose(state, client, &m).await;
    let thread = match (&m.thread, m.dm) {
        (Some(t), _) => Some(t.as_str()),
        (None, true) => None,
        (None, false) => Some(m.ts.as_str()),
    };
    let reply = match thread {
        Some(t) => format!("uplink slack reply {} --thread {t}", m.channel),
        None => format!("uplink slack reply {}", m.channel),
    };
    let source = Source::from(from, Some(reply));
    let told = {
        let state = state.clone();
        tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
            let _one = state.telling.lock().unwrap_or_else(|e| e.into_inner());
            Ok(state
                .host
                .core(&state.workspace)?
                .tell_control(&body, &source)?)
        })
        .await
    };
    let mark = match told {
        Ok(Ok(())) => ACK,
        Ok(Err(e)) => {
            eprintln!("uplink: slack: telling control: {e:#}");
            FAILED
        }
        Err(e) => {
            eprintln!("uplink: slack: telling control: {e}");
            FAILED
        }
    };
    react(state, client, &m, mark).await;
}

/// A message in a watched thread: on the bus, and in the outbox of each unit
/// that watches it.
async fn publish(state: &State, client: &SlackHyperClient, m: Message) {
    let mut ids: BTreeSet<String> = users(&m.text).into_iter().collect();
    ids.insert(m.user.clone());
    let names = state.resolve(client, ids).await;
    let reply = Reply {
        user: names.get(&m.user).cloned().unwrap_or(m.user.clone()),
        text: render(&m.text, &names),
        channel: m.channel.clone(),
        thread: m.thread.clone().unwrap_or_default(),
        ts: m.ts.clone(),
    };
    let state = state.clone();
    let routed = tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
        state
            .host
            .core(&state.workspace)?
            .route(&News::Slack(reply.clone()))?;
        state.host.publish(Event::Slack {
            workspace: state.workspace.clone(),
            reply,
        });
        Ok(())
    })
    .await;
    match routed {
        Ok(Ok(())) => {}
        Ok(Err(e)) => eprintln!("uplink: slack: a watched thread: {e:#}"),
        Err(e) => eprintln!("uplink: slack: a watched thread: {e}"),
    }
}

/// The text control reads, and where it came from: `slack · #ops`.
async fn compose(state: &State, client: &SlackHyperClient, m: &Message) -> (String, String) {
    let earlier = match &m.thread {
        Some(t) if *t != m.ts => thread(state, client, &m.channel, t, &m.ts).await,
        _ => Vec::new(),
    };
    let mut ids: BTreeSet<String> = users(&m.text).into_iter().collect();
    for (user, text) in &earlier {
        ids.insert(user.clone());
        ids.extend(users(text));
    }
    if !m.dm {
        ids.insert(m.channel.clone());
    }
    let names = state.resolve(client, ids).await;

    let mut body = render(strip_mentions(&m.text), &names);
    if !earlier.is_empty() {
        body.push_str("\n\nEarlier in the thread:");
        for (user, text) in &earlier {
            let who = names.get(user).map_or(user.as_str(), String::as_str);
            let text = render(text, &names).replace('\n', "\n  ");
            body.push_str(&format!("\n- {who}: {text}"));
        }
    }
    let from = if m.dm {
        "slack · DM".to_string()
    } else {
        format!("slack · {}", names.get(&m.channel).unwrap_or(&m.channel))
    };
    (body, from)
}

/// The last `CONTEXT` messages of a thread before `before`, as (user, text).
async fn thread(
    state: &State,
    client: &SlackHyperClient,
    channel: &str,
    thread: &str,
    before: &str,
) -> Vec<(String, String)> {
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
            return Vec::new();
        }
    };
    let earlier: Vec<_> = messages
        .into_iter()
        .take_while(|h| h.origin.ts.0 != before)
        .filter_map(|h| Some((h.sender.user?.0, h.content.text?)))
        .collect();
    earlier[earlier.len().saturating_sub(CONTEXT)..].to_vec()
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

impl State {
    fn watched(&self, channel: &str, thread: &str) -> bool {
        self.host
            .core(&self.workspace)
            .is_ok_and(|w| w.watches_thread(channel, thread))
    }

    /// Records `id`; true if it was already there.
    fn seen(&self, id: &str) -> bool {
        let mut seen = self.seen.lock().unwrap_or_else(|e| e.into_inner());
        if seen.iter().any(|s| s == id) {
            return true;
        }
        if seen.len() == SEEN {
            seen.pop_front();
        }
        seen.push_back(id.to_string());
        false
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
fn users(text: &str) -> Vec<String> {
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

/// `text` without the mentions it opens with: `<@bot> do it` is `do it`.
fn strip_mentions(text: &str) -> &str {
    let mut rest = text.trim_start();
    while let Some(after) = rest.strip_prefix("<@") {
        let Some(end) = after.find('>') else { break };
        rest = after[end + 1..].trim_start();
    }
    rest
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
        assert_eq!(
            strip_mentions(" <@B1> <@B2|bot>  do it <@U1>"),
            "do it <@U1>"
        );
        assert_eq!(render("a < b", &names), "a < b");
    }
}

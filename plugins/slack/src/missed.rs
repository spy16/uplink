//! What was written while uplink was off, asleep or offline. Slack keeps no
//! events for an app that is not connected, so on each connection uplink reads
//! the channels it is in from when it last heard anything, and hands over what
//! it would have been sent.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use slack_morphism::errors::SlackClientError;
use slack_morphism::prelude::*;
use uplink_api::core::{store, time};

use crate::Link;
use crate::listen::{Message, State, handle, text, users};

// ===== constants =====

const MINUTE: i64 = 60_000;
const DAY: i64 = 24 * 60 * MINUTE;
/// The longest uplink reads back.
const MOST: i64 = 3 * DAY;
/// How old a thread's first message may be for its new replies to be found.
const THREADS: i64 = 7 * DAY;
/// How often the connection is looked at.
const BEAT: Duration = Duration::from_secs(60);
/// How soon it is looked at again when it is not up.
const SOON: Duration = Duration::from_secs(10);
/// This long without a beat is a Mac that slept, or a network that was gone.
const QUIET: i64 = 3 * MINUTE;
/// A dead connection is noticed only after a while: what came in that time is
/// read again when there is a new one.
const OVERLAP: i64 = 10 * MINUTE;
/// The last messages handed over, so none is twice.
const SEEN: usize = 1024;
const PAGE: u16 = 200;
/// The most pages read of one channel.
const PAGES: usize = 10;
/// How often a call is tried that Slack asks to slow down for.
const TRIES: usize = 6;

// ===== types =====

/// What outlives the app: until when Slack was heard, and what was handed on.
#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Memory {
    #[serde(skip)]
    path: PathBuf,
    heard: i64,
    /// When this memory began. What came before it was handed over, or not,
    /// by a build that kept none.
    #[serde(default)]
    born: i64,
    seen: VecDeque<String>,
}

impl Memory {
    /// A first run has missed nothing.
    pub(crate) fn read(path: PathBuf) -> Self {
        let kept = store::read(&path).ok();
        let kept = kept.and_then(|raw| serde_json::from_str::<Self>(&raw).ok());
        let now = time::now_ms();
        let mut memory = kept.unwrap_or_else(|| Self {
            heard: now,
            born: now,
            ..Self::default()
        });
        memory.path = path;
        memory
    }

    /// Records `id`; true if it was already there.
    pub(crate) fn seen(&mut self, id: &str) -> bool {
        if self.seen.iter().any(|s| s == id) {
            return true;
        }
        if self.seen.len() == SEEN {
            self.seen.pop_front();
        }
        self.seen.push_back(id.to_string());
        self.write();
        false
    }

    fn write(&self) {
        let raw = serde_json::to_string(self).unwrap_or_default();
        if let Err(e) = store::write(&self.path, &raw) {
            eprintln!("uplink: slack: {e}");
        }
    }
}

// ===== API =====

/// Says how the connection is, and reads what was missed each time it is new
/// or was away. Never returns.
pub(crate) async fn keep(state: &State, client: &SlackHyperClient) {
    // Whether Slack ever said hello: until then nothing is heard.
    let mut met = false;
    loop {
        let wait = if crate::link(&state.workspace) == Link::Up {
            BEAT
        } else {
            SOON
        };
        let hello = tokio::time::timeout(wait, state.hello.notified()).await;
        met |= hello.is_ok();
        let now = time::now_ms();
        let bot = match client.open_session(&state.keys.bot).auth_test().await {
            Ok(me) => me.user_id.0,
            Err(e) => {
                state.link(Link::Down(why(&e)));
                continue;
            }
        };
        if !met {
            state.link(Link::Connecting);
            continue;
        }
        let (heard, born) = {
            let memory = state.memory();
            (memory.heard, memory.born)
        };
        if let Some(since) = since(heard, now, hello.is_ok()) {
            let since = since.max(born);
            state.link(Link::Reading);
            if let Err(e) = read(state, client, &bot, since).await {
                eprintln!("uplink: slack: reading what was missed: {e}");
                state.link(Link::Down(why(&e)));
                continue;
            }
        }
        let mut memory = state.memory();
        memory.heard = now;
        memory.write();
        drop(memory);
        state.link(Link::Up);
    }
}

/// From when to read, if at all: `heard` is when uplink last was connected,
/// and `hello` whether this connection is new.
fn since(heard: i64, now: i64, hello: bool) -> Option<i64> {
    let from = match hello {
        true => heard.min(now - OVERLAP),
        false if now - heard > QUIET => heard,
        false => return None,
    };
    Some(from.max(now - MOST))
}

// ===== private =====

/// Hands over every message since `since` that uplink would have been sent,
/// the oldest first.
async fn read(state: &State, client: &SlackHyperClient, bot: &str, since: i64) -> ClientResult<()> {
    let mut found: HashMap<(String, String), Message> = HashMap::new();
    let mut threads = state.watched_threads();
    for channel in channels(state, client).await? {
        let listed = match history(state, client, &channel, since - THREADS).await {
            Ok(listed) => listed,
            // One it was removed from a moment ago, say; the others still count.
            Err(SlackClientError::ApiError(e)) => {
                eprintln!("uplink: slack: reading {channel}: {e}");
                continue;
            }
            Err(e) => return Err(e),
        };
        for m in listed {
            let replied = m
                .parent
                .latest_reply
                .as_ref()
                .is_some_and(|t| ms(t) >= since);
            if replied {
                threads.push((channel.clone(), m.origin.ts.0.clone()));
            }
            keep_if_late(&mut found, &channel, m, bot, since);
        }
    }
    threads.sort();
    threads.dedup();
    for (channel, thread) in threads {
        match replies(state, client, &channel, &thread, since).await {
            Ok(listed) => listed
                .into_iter()
                .for_each(|m| keep_if_late(&mut found, &channel, m, bot, since)),
            Err(SlackClientError::ApiError(e)) => {
                eprintln!("uplink: slack: reading a thread in {channel}: {e}");
            }
            Err(e) => return Err(e),
        }
    }
    let mut found: Vec<Message> = found.into_values().collect();
    found.sort_by(|a, b| a.ts.cmp(&b.ts));
    for m in found {
        handle(state, client, m).await;
    }
    Ok(())
}

fn keep_if_late(
    found: &mut HashMap<(String, String), Message>,
    channel: &str,
    m: SlackHistoryMessage,
    bot: &str,
    since: i64,
) {
    use SlackMessageEventType::{FileShare, ThreadBroadcast};
    let said = matches!(m.subtype, None | Some(FileShare | ThreadBroadcast));
    let sent = ms(&m.origin.ts);
    let (Some(user), true) = (m.sender.user, said && m.sender.bot_id.is_none()) else {
        return;
    };
    if sent < since {
        return;
    }
    let ts = m.origin.ts.0;
    let text = text(m.content);
    let dm = channel.starts_with('D');
    found.insert(
        (channel.to_string(), ts.clone()),
        Message {
            user: user.0,
            channel: channel.to_string(),
            // The first message of a thread names itself as the thread.
            thread: m.origin.thread_ts.map(|t| t.0).filter(|t| *t != ts),
            ts,
            to_bot: dm || users(&text).iter().any(|u| u == bot),
            text,
            dm,
            missed: Some(sent),
        },
    );
}

/// The channels the bot is in, and its DM with the person.
async fn channels(state: &State, client: &SlackHyperClient) -> ClientResult<Vec<String>> {
    use SlackConversationType::{Im, Mpim, Private, Public};
    let session = client.open_session(&state.keys.bot);
    let mut types = vec![Public, Private, Mpim, Im];
    let mut out = Vec::new();
    let mut cursor: Option<SlackCursorId> = None;
    loop {
        let req = SlackApiUsersConversationsRequest::new()
            .with_types(types.clone())
            .with_exclude_archived(true)
            .with_limit(PAGE)
            .opt_cursor(cursor.clone());
        let page = match patient(async || session.users_conversations(&req).await).await {
            Ok(page) => page,
            // Listing DMs takes scopes the app may not have been given.
            Err(SlackClientError::ApiError(e)) if e.code == "missing_scope" && types.len() > 2 => {
                types.truncate(2);
                continue;
            }
            Err(e) => return Err(e),
        };
        out.extend(page.channels.into_iter().map(|c| c.id.0));
        cursor = page.response_metadata.and_then(|m| m.next_cursor);
        if cursor.as_ref().is_none_or(|c| c.0.is_empty()) {
            break;
        }
    }
    let open = SlackApiConversationsOpenRequest::new()
        .with_users(vec![SlackUserId(state.keys.owner.clone())]);
    if let Ok(dm) = patient(async || session.conversations_open(&open).await).await {
        out.push(dm.channel.id.0);
    }
    out.sort();
    out.dedup();
    Ok(out)
}

async fn history(
    state: &State,
    client: &SlackHyperClient,
    channel: &str,
    since: i64,
) -> ClientResult<Vec<SlackHistoryMessage>> {
    let session = client.open_session(&state.keys.bot);
    let mut out = Vec::new();
    let mut cursor: Option<SlackCursorId> = None;
    for _ in 0..PAGES {
        let req = SlackApiConversationsHistoryRequest::new()
            .with_channel(SlackChannelId(channel.to_string()))
            .with_oldest(ts(since))
            .with_limit(PAGE)
            .opt_cursor(cursor.clone());
        let page = patient(async || session.conversations_history(&req).await).await?;
        out.extend(page.messages);
        cursor = page.response_metadata.and_then(|m| m.next_cursor);
        if cursor.as_ref().is_none_or(|c| c.0.is_empty()) {
            break;
        }
    }
    Ok(out)
}

async fn replies(
    state: &State,
    client: &SlackHyperClient,
    channel: &str,
    thread: &str,
    since: i64,
) -> ClientResult<Vec<SlackHistoryMessage>> {
    let req = SlackApiConversationsRepliesRequest::new(
        SlackChannelId(channel.to_string()),
        SlackTs(thread.to_string()),
    )
    .with_oldest(ts(since))
    .with_limit(PAGE);
    let session = client.open_session(&state.keys.bot);
    let page = patient(async || session.conversations_replies(&req).await).await?;
    Ok(page.messages)
}

/// `call`, again after as long as Slack asks for when it is called too often.
async fn patient<T>(call: impl AsyncFn() -> ClientResult<T>) -> ClientResult<T> {
    let mut tries = 1;
    loop {
        match call().await {
            Err(SlackClientError::RateLimitError(e)) if tries < TRIES => {
                tries += 1;
                tokio::time::sleep(e.retry_after.unwrap_or(Duration::from_secs(10))).await;
            }
            other => return other,
        }
    }
}

/// What a person can read of why Slack did not answer.
fn why(e: &SlackClientError) -> String {
    match e {
        SlackClientError::ApiError(e) => e.code.replace('_', " "),
        SlackClientError::RateLimitError(_) => "called too often".into(),
        _ => "offline".into(),
    }
}

/// `1729.000100` as milliseconds, and back.
fn ms(ts: &SlackTs) -> i64 {
    ts.0.parse::<f64>().map_or(0, |s| (s * 1000.) as i64)
}

fn ts(ms: i64) -> SlackTs {
    SlackTs(format!("{}.{:03}000", ms / 1000, ms % 1000))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_reads_back_to_where_it_was_last_connected() {
        let now = 100 * DAY;
        assert_eq!(since(now - MINUTE, now, false), None, "a usual beat");
        assert_eq!(
            since(now - 8 * 60 * MINUTE, now, false),
            Some(now - 8 * 60 * MINUTE)
        );
        assert_eq!(since(now - MINUTE, now, true), Some(now - OVERLAP));
        assert_eq!(since(now - DAY, now, true), Some(now - DAY));
        assert_eq!(since(now - 30 * DAY, now, true), Some(now - MOST));
    }

    #[test]
    fn slack_times_go_there_and_back() {
        assert_eq!(ms(&SlackTs("1767225600.250100".into())), 1_767_225_600_250);
        assert_eq!(ts(1_767_225_600_250).0, "1767225600.250000");
    }
}

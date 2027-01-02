//! Slack: the person's mentions of the bot and DMs to it reach control, and
//! agents answer as the bot with `uplink slack reply`. The connection lives
//! in the app; what was written while that was shut is read when it opens.

mod listen;
mod missed;
#[cfg(feature = "ui")]
mod ui;

use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, anyhow};
use slack_morphism::prelude::*;
use uplink_api::core::config;
use uplink_api::{Host, Plugin};

// ===== constants =====

pub const ID: &str = "slack";
const SKILLS: &[(&str, &str)] = &[(
    "uplink-slack",
    include_str!("../assets/uplink-slack/SKILL.md"),
)];

/// How the one connection is, and the workspace it feeds.
static LINK: Mutex<(String, Link)> = Mutex::new((String::new(), Link::Off));

// ===== public types =====

pub struct Slack;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Link {
    /// The plugin is off, or feeds another workspace.
    Off,
    Connecting,
    /// Handing over what was written while it was away.
    Reading,
    Up,
    /// And why.
    Down(String),
}

#[cfg(feature = "ui")]
pub use ui::SlackUi;

// ===== public API =====

/// How Slack's connection to `workspace` is.
pub fn link(workspace: &str) -> Link {
    let (fed, link) = &*LINK.lock().unwrap_or_else(|e| e.into_inner());
    match fed == workspace {
        true => link.clone(),
        false => Link::Off,
    }
}

/// Posts `text` to `channel`, in `thread` if given. With `blocks` (a JSON
/// array of Block Kit blocks, or a message object with `blocks` and
/// `attachments`) `text` is only the notification fallback; without, `text`
/// is Markdown.
pub fn reply(
    host: &Host,
    channel: &str,
    thread: Option<&str>,
    text: &str,
    blocks: Option<&str>,
) -> Result<()> {
    let keys = Keys::of(host)?;
    let content = content(text, blocks)?;
    block_on(async {
        let client = client()?;
        post(&client, &keys.bot, channel, thread, content).await
    })
}

/// Sends `text` to the person as a DM from the bot.
pub fn notify(host: &Host, text: &str, blocks: Option<&str>) -> Result<()> {
    let keys = Keys::of(host)?;
    let content = content(text, blocks)?;
    block_on(async {
        let client = client()?;
        let open = SlackApiConversationsOpenRequest::new()
            .with_users(vec![SlackUserId(keys.owner.clone())]);
        let dm = client
            .open_session(&keys.bot)
            .conversations_open(&open)
            .await
            .context("slack conversations.open")?
            .channel
            .id;
        post(&client, &keys.bot, &dm.0, None, content).await
    })
}

// ===== trait impls =====

impl Plugin for Slack {
    fn id(&self) -> &'static str {
        ID
    }

    fn enabled_by_default(&self) -> bool {
        false
    }

    fn start(&self, host: &Arc<Host>) {
        listen::start(host.clone());
    }

    fn skills(&self) -> &[(&'static str, &'static str)] {
        SKILLS
    }
}

// ===== private =====

/// `[slack]` in the base config.
#[derive(Clone)]
struct Keys {
    bot: SlackApiToken,
    app: SlackApiToken,
    /// The one person the bot listens to.
    owner: String,
}

impl Keys {
    fn of(host: &Host) -> Result<Self> {
        let s = host.config().slack.clone().unwrap_or_default();
        let need = |v: Option<String>, key: &str| {
            v.filter(|v| !v.is_empty())
                .ok_or_else(|| anyhow!("no slack.{key} in {}", config::base_path().display()))
        };
        let token = |v: String| SlackApiToken::new(SlackApiTokenValue(v));
        Ok(Self {
            bot: token(need(s.bot_token, "bot_token")?),
            app: token(need(s.app_token, "app_token")?),
            owner: need(s.user_id, "user_id")?,
        })
    }
}

fn client() -> Result<SlackHyperClient> {
    Ok(SlackClient::new(
        SlackClientHyperConnector::new().context("slack connector")?,
    ))
}

fn block_on<T>(f: impl Future<Output = Result<T>>) -> Result<T> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(f)
}

fn content(text: &str, blocks: Option<&str>) -> Result<SlackMessageContent> {
    let content = match blocks {
        Some(json) if json.trim_start().starts_with('{') => serde_json::from_str(json)
            .context("--blocks: not a message object with blocks and attachments")?,
        Some(json) => SlackMessageContent::new().with_blocks(
            serde_json::from_str(json).context("--blocks: not a JSON array of blocks")?,
        ),
        None => SlackMessageContent::new()
            .with_blocks(vec![SlackMarkdownBlock::new(text.to_string()).into()]),
    };
    Ok(content.with_text(text.to_string()))
}

async fn post(
    client: &SlackHyperClient,
    token: &SlackApiToken,
    channel: &str,
    thread: Option<&str>,
    content: SlackMessageContent,
) -> Result<()> {
    let mut req = SlackApiChatPostMessageRequest::new(SlackChannelId(channel.to_string()), content)
        .with_unfurl_links(false)
        .with_unfurl_media(false);
    if let Some(ts) = thread {
        req = req.with_thread_ts(SlackTs(ts.to_string()));
    }
    client
        .open_session(token)
        .chat_post_message(&req)
        .await
        .context("slack chat.postMessage")?;
    Ok(())
}

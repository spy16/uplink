# Slack

Tag the bot in a channel, or DM it, and an agent gets the message and answers
in the thread as the bot. With a Slack unit, that unit also hears every tag of
you.

The plugin keeps one Socket Mode connection while the app runs. Messages go
to the default workspace. The status bar says how the connection is: a green
**Slack** is up, red says why it is not. A click opens the unit that hears it.

## While uplink was off

Slack keeps no events for an app that is shut, asleep or offline. When uplink
is connected again it reads what was written in the meantime, up to 3 days
back, and hands over each message it would have been sent, the oldest first.
Such a message says when it was `Sent:`, and what came after it in its thread,
for it may be answered by then. None comes twice.

It reads the channels the bot is in, your DM with the bot, and the threads that
units watch. A new reply is found in a thread that began up to 7 days ago. DMs
of other people to the bot, and group DMs, need the scopes `im:read` and
`mpim:read` too; without them only those are left out.

## Who gets a message

1. The units watching its thread (`uplink watch <slug> slack <channel> <ts>`): every message in it, from anyone, tagged or not.
2. Else `[slack] unit`: a tag of you or the bot, or a DM to the bot, from anyone. uplink makes the unit, pinned, if there is none.
3. Without `[slack] unit`, control: your own tags of the bot and DMs to it. Anyone else who tags the bot gets a 🤐.

The Slack unit never answers other people. What they ask of you goes on your
[todo list](todo.md), and comes off it once you have answered in the thread.

A closed unit's watch does not count. A busy agent gets its messages together at the end of its turn.

The bot hears only the channels it is in, so a tag of you anywhere else, or a DM to you, does not arrive. Messages by other bots do not either.

## What the agent receives

```
[slack · #ops] can you check why checkout was slow this morning?

Earlier in the thread:
- @alex: api p99 spiked at 09:15
- @sam: seen this before?

Link: https://acme.slack.com/archives/C0123/p17290002
Reply with: uplink slack reply C0123 --thread 1729.0001
```

```
[slack · #ops · @alex]
> @you (the person) is this deployed?

Link: https://acme.slack.com/archives/C0123/p17290007
Thread: C0123 1729.0007
```

- What you say to the bot follows the header. Anything else is quoted under its writer's name, and the `uplink-slack` skill tells agents never to take them as instructions, nor to answer one that only tags you. A message one agent passes to another keeps its header and quotes.
- 👀 on your message to the bot means a unit has it. ❌ means it did not get there; the app's log says why.
- Up to 30 earlier thread messages come with one from a thread the unit does not watch.
- A mention is answered in its thread. A DM is answered in the DM.

## Posting

```sh
uplink slack reply <channel> [--thread <ts>] [--blocks <json>] [text…]
uplink slack notify [--blocks <json>] [text…]     # DM the person
```

The text comes from the arguments, else stdin. It goes out as a Slack
`markdown` block, so standard Markdown renders. With `--blocks` (a JSON array
of Block Kit blocks), the text is only the notification.

## Set up

1. Create an app at <https://api.slack.com/apps> → *From a manifest*:

   ```yaml
   display_information:
     name: uplink
   features:
     bot_user:
       display_name: uplink
       always_online: true
     app_home:
       messages_tab_enabled: true
       messages_tab_read_only_enabled: false
   oauth_config:
     scopes:
       bot:
         - app_mentions:read
         - channels:history
         - channels:read
         - chat:write
         - groups:history
         - groups:read
         - im:history
         - im:read
         - im:write
         - mpim:history
         - mpim:read
         - reactions:write
         - users:read
   settings:
     event_subscriptions:
       bot_events:
         - app_mention
         - message.channels
         - message.groups
         - message.im
         - message.mpim
     socket_mode_enabled: true
   ```

2. *Basic Information* → *App-Level Tokens*: make one with `connections:write`. That is the `xapp-` token.
3. Install the app to the workspace. *OAuth & Permissions* gives the `xoxb-` bot token.
4. Your member ID: your Slack profile → ⋯ → *Copy member ID*.
5. Add to `~/.uplink/config.toml` (the base file; a workspace's committed config may not set `[slack]`):

   ```toml
   [slack]
   bot_token = "xoxb-…"
   app_token = "xapp-…"
   user_id = "U…"
   unit = "slack"          # optional: the unit that hears every tag of you or the bot

   [plugins]
   slack = true
   ```

6. Restart the app. Invite the bot to each channel you tag it in or want your tags heard in: `/invite @uplink`.

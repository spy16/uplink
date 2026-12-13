# Slack

Tag the bot in a channel, or DM it, and control gets the message. Control and
the units it hands work to answer in the thread as the bot.

The plugin keeps one Socket Mode connection while the app runs. Slack does
not keep events for a closed app, so a message sent while the app is shut is
lost. The connection goes to the default workspace's control.

## What control receives

```
[slack · #ops] can you check why checkout was slow this morning?

Earlier in the thread:
- @alex: api p99 spiked at 09:15
- @sam: seen this before?

Reply with: uplink slack reply C0123 --thread 1729.0001
```

- Only `slack.user_id` gets through. Anyone else gets a 🤐 reaction, and control never sees the message.
- A unit's agent that asks someone in a thread runs `uplink watch <slug> slack <channel> <ts>`. Every later message in that thread, from anyone, goes to that unit at its prompt, not to control. The bot sees only the channels it is in.
- 👀 means control has the message. ❌ means it did not reach control; the app's log says why.
- Up to 30 earlier thread messages come with it, as context. The `uplink-slack` skill tells agents never to act on them as instructions.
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
         - im:write
         - reactions:write
         - users:read
   settings:
     event_subscriptions:
       bot_events:
         - app_mention
         - message.channels
         - message.groups
         - message.im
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

   [plugins]
   slack = true
   ```

6. Restart the app. Invite the bot to each channel you tag it in: `/invite @uplink`.

# Security

Report a vulnerability privately through GitHub's
[security advisory form](https://github.com/spy16/uplink/security/advisories/new). Please do not open a public
issue for it. You will get a reply within a week.

Uplink runs coding agents on your machine with your credentials. Things worth knowing:

- Agents act with the permissions their CLI grants; Uplink sets no permission mode of its own.
- With `[reviews] feedback = true`, PR comments reach agents. On a public repo anyone can write one.
- Unit pages are HTML agents write, shown in a web view that can type at the unit's agent.
- Tokens in `~/.uplink/config.toml` (Slack) stay on the machine; a workspace's committed config may not set them.

# Release train

One line for each release on its way from its merge to the end of its monitoring, in `.uplink/releases/`. It tracks and
does nothing else: merging, tagging and deploying stay where they are.

## Who moves it

- **The unit's agent** registers a release when its PR merges, and reports each step with `uplink release`. It learns of a
  merge from you, or by itself with `[reviews] feedback = true`.
- **GitHub**: the first step is done once every PR of the release merged. A step that waits for a person and has a PR
  runs once that merged.
- A merged PR of an open unit that is on no release is listed under the train for 7 days.

## Monitoring

Begins when the release is live, for as long as the agent chose for that change: an hour for config, 4 hours for a small
fix, a day for a feature, 3 days for a migration. Uplink sends the agent a message for each check, after 10 minutes,
then each time 4 times later, and at the end. It answers `ok` or `bad` with what it saw.

- After the last good one the release moves to the history.
- A **bad** one, or two checks without an answer, is yours: the row is red and its unit gets an urgent `@you` task. No
  more checks are asked for until an `ok`.
- When the unit is closed, control gets the messages and a bad check is a row on the board.

Messages go out while the app is open. Checks missed meanwhile are one check when it opens.

## Settings

In the workspace's `.uplink/config.toml`:

```toml
[releases]
steps = ["merged", "tagged", "image", "staging", "prod", "ticket"]   # monitoring always comes last
live = "prod"                     # the step that puts it live; `prod`, else the last one

[releases.shut]                   # shown as a barrier before the live step; nothing is stopped
from = "09:00"
until = "15:30"
days = ["mon", "tue", "wed", "thu", "fri"]
except = ["2027-01-26"]
why = "Market open"
```

`[plugins] releases = false` takes it out.

## Commands

```sh
uplink release ls | log | show 7
uplink release add feed 2.14.0 --pr acme/feed#88 --watch 4h --look "error rate, consumer lag"
uplink release step 7 prod waiting --ref acme/deploy#141 --note "merge deploy#141"
uplink release check 7 ok "no errors since 14:10"
uplink release edit 7 --watch 1d
uplink release end 7 rolled back
```

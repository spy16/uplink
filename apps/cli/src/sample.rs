//! Made-up work in a new workspace, to look around in before there is any of
//! one's own.

use std::path::Path;

use anyhow::Result;
use uplink_api::core::config::{self, Config};
use uplink_api::core::github::{Cache, Pr};
use uplink_api::core::workspace::INTERNAL;
use uplink_api::core::{store, time};
use uplink_todo::api::{self as todos, Priority, Todo};

/// Nobody is behind these PRs, so GitHub is not asked about them.
const CONFIG: &str = "[github]\norg = \"example\"\npoll_secs = 4000000000\n";

/// Each unit's title, and its README under that.
const UNITS: &[(&str, &str)] = &[
    (
        "Checkout is slow for large carts",
        "One query per item. Fix: ask for all prices at once. #checkout

## Tasks

- [x] `@agent` measure a cart of 100 items: 4.0 s
- [x] `@agent` ask for all prices at once → web#61
- [ ] `@you` `!review` web#61
- [ ] `@agent` measure it again after the release

## PRs

- web#61

## Notes

- [how-prices-are-read § The cache](../../notes/how-prices-are-read.md#the-cache)
",
    ),
    (
        "Where old invoices go",
        "Invoices older than two years fill the main database.

## Tasks

- [ ] `@you` decide the store: a second Postgres, or files in a bucket; the second is cheaper and slower to search
- [ ] `@agent` write the mover for it
",
    ),
    (
        "Remove the beta banner",
        "The beta ended in spring.

## Tasks

- [x] `@agent` find every place that shows it
- [ ] `@you` approve: may it go on Friday?
- [ ] `@agent` remove it
",
    ),
    (
        "Weekly numbers by mail",
        "Sent by hand today.

## Tasks

- [x] `@agent` draft the mail → jobs#17
- [ ] `@maya` review jobs#17
- [ ] `@you` `!deploy` turn it on after Monday's run

## PRs

- jobs#17
",
    ),
    (
        "Move the docs to the new site",
        "## Tasks

- [x] `@agent` copy the pages
- [ ] `@you` merge docs#9
- [ ] `@you` tell support about the new address

## PRs

- docs#9
",
    ),
    (
        "Faster test runs",
        "Twelve minutes, half of it one suite.

## Tasks

- [ ] `@agent` split the slow suite
- [ ] `@agent` run the parts side by side
",
    ),
];

const NOTE: &str = "Prices come from the price service, **never** from the cart.

1. The page sends the items it shows.
2. The service answers with one price for each, and when that ends.

## The cache

A price is kept until it ends, five minutes at the most.

| Cart | One by one | At once |
|---|---|---|
| 10 items | 0.4 s | **0.06 s** |
| 100 items | 4.0 s | **0.07 s** |
";

/// Fills the workspace at `root`, which was made a moment ago.
pub fn fill(root: &Path) -> Result<()> {
    store::write(&root.join(INTERNAL).join(config::FILE), CONFIG)?;
    let ws = Config::load(Some(root)).open(root)?;
    for (title, body) in UNITS {
        ws.new_unit_with(title, body)?;
    }
    let now = time::now_ms();
    ws.defer(
        "faster-test-runs",
        Some(now + 2 * 86_400_000),
        "after the release",
    )?;
    ws.new_note("How prices are read", NOTE)?;

    let pr = |repo: &str, n: u32, state: &str, title: &str, by: &str| {
        let pr = Pr {
            state: state.into(),
            title: title.into(),
            url: format!("https://github.com/example/{repo}/pull/{n}"),
            author: by.into(),
            review: (state == "open").then(|| "review required".into()),
            checks: (state == "open").then(|| "passing".into()),
            additions: 38,
            deletions: 12,
            ..serde_json::from_str(r#"{"state":"","title":"","review":null,"url":""}"#)
                .expect("the least a PR has")
        };
        (format!("example/{repo}#{n}"), pr)
    };
    let cache = Cache {
        fetched_ms: now,
        viewer: "you".into(),
        prs: [
            pr("web", 61, "open", "Ask for all prices at once", "you"),
            pr("jobs", 17, "open", "Weekly numbers by mail", "you"),
            pr("docs", 9, "open", "Move the docs", "sam"),
        ]
        .into(),
        ..Cache::default()
    };
    ws.keep_prs(&cache)?;

    let day = time::day_start_local(now);
    for todo in [
        Todo {
            title: "Answer Maya about the launch date".into(),
            kind: todos::Kind::Answer,
            from: Some("@maya".into()),
            priority: Priority::High,
            ..Todo::default()
        },
        Todo {
            title: "Book the room for the demo".into(),
            before: Some(day + 2 * 86_400_000 + 18 * 3_600_000),
            ..Todo::default()
        },
    ] {
        todos::put(&ws, todo)?;
    }
    Ok(())
}
